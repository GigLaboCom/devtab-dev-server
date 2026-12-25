//! The Linux implementation of the system boundary (`sys/mod.rs` names the interface), and with `macos.rs` the only
//! module of the companion with `unsafe` code: thin calls into the C library that the standard library does not
//! offer. Each function checks its arguments and the call's result; nothing here keeps raw pointers past the call.
//!
//! - peer credentials of a unix socket: `getsockopt(SOL_SOCKET, SO_PEERCRED)` (`struct ucred`: pid, uid, gid). Linux
//!   has no audit token: [`AuditToken`] is the peer's pid with the time it started (`/proc/<pid>/stat`, field 22),
//!   so that a check made a moment later notices a pid that another process took meanwhile;
//! - whether the peer is sandboxed, from what `/proc` shows about it ([`sandboxed`]): namespaces other than the
//!   supervisor's (bubblewrap, Flatpak, firejail, containers), a seccomp filter, an `AppArmor` profile in enforce mode,
//!   Flatpak's `.flatpak-info`, a Snap's cgroup. A sandbox that leaves none of these marks (Landlock alone) cannot be
//!   told apart: a residual risk, named in `docs/linux.md`;
//! - a process's executable, current folder and terminal: `/proc/<pid>/exe`, `/proc/<pid>/cwd`, `/proc/<pid>/stat`;
//! - the person's login shell from the user database: `getpwuid_r`;
//! - process groups of the children it starts: a new group at spawn (`setpgid` through the standard library),
//!   `kill(-pgid, SIGTERM | SIGKILL)`, `kill(-pgid, 0)` to see whether one is gone;
//! - whether a volume is local and case-sensitive, and its free space: `statfs` (the file system's type) and the
//!   `FS_IOC_GETFLAGS` casefold flag, `statvfs`;
//! - the process's file creation mask: `umask`;
//! - close-on-exec for descriptors the process inherited, and for every descriptor above 2 in a child it starts,
//!   between fork and exec (`pre_exec`): `close_range(CLOSE_RANGE_CLOEXEC)` in the crate `devtab-fds`;
//! - the process's environment, replaced once at start while it has one thread (`/proc/self/status`, `Threads:`).
//!
//! Without `unsafe`: where the Chromium browsers keep their data and executables (`browsers`), starting a browser
//! (`launch`), the system's entries of "Open With" and links (`integration`: `.desktop` files and the desktop
//! database) and telling the person (`notify`: kept for a taker, as on macOS; Linux has no menu bar program yet).

#![allow(unsafe_code)]

use std::ffi::{CString, c_char, c_int, c_void};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// Linux has no audit token. What stands for it: the peer's pid and the time it started, in clock ticks since boot
/// (`/proc/<pid>/stat`, field 22); a pid reused by another process has another start time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuditToken {
    pub pid: i32,
    /// `None` when `/proc` did not say.
    pub start_time: Option<u64>,
}

/// What the kernel says about the other end of a unix socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCred {
    pub uid: u32,
    pub pid: i32,
    pub token: AuditToken,
}

/// The peer's user id and pid (`SO_PEERCRED`: as they were when it connected), and its start time.
pub fn peer_cred(stream: &UnixStream) -> io::Result<PeerCred> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = libc::socklen_t::try_from(size_of::<libc::ucred>())
        .map_err(|_| io::Error::other("option too large"))?;
    // SAFETY: `cred` is a valid, writable `ucred` of `len` bytes for the duration of the call; the kernel writes at
    // most `len` bytes and reports how many in `len`, which is checked below.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast::<c_void>(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != size_of::<libc::ucred>() || cred.pid <= 0 {
        return Err(io::Error::other("no peer credentials"));
    }
    Ok(PeerCred {
        uid: cred.uid,
        pid: cred.pid,
        token: AuditToken {
            pid: cred.pid,
            start_time: start_time(cred.pid),
        },
    })
}

/// The fields of `/proc/<pid>/stat` after the command name (which may hold spaces and parentheses): the first one is
/// the state (field 3).
fn stat_fields(pid: i32) -> Option<Vec<String>> {
    if pid <= 0 {
        return None;
    }
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after = &text[text.rfind(')')? + 1..];
    Some(after.split_whitespace().map(str::to_owned).collect())
}

/// When a process started, in clock ticks since boot (field 22 of `/proc/<pid>/stat`).
fn start_time(pid: i32) -> Option<u64> {
    stat_fields(pid)?.get(22 - 3)?.parse().ok()
}

/// A namespace of a process (`/proc/<pid>/ns/<name>`, e.g. `mnt:[4026531841]`); `None` when it cannot be read.
fn namespace(pid: &str, name: &str) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/ns/{name}")).ok()
}

/// One line of `/proc/<pid>/status`, its value trimmed.
fn status_field(pid: &str, field: &str) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(field)?.strip_prefix(':'))
        .map(|v| v.trim().to_owned())
}

/// The namespaces a sandbox makes for what it runs: another user, mount or pid namespace than the supervisor's own
/// means the peer runs inside one (bubblewrap, Flatpak, firejail, a container).
const SANDBOX_NAMESPACES: &[&str] = &["user", "mnt", "pid"];

/// Facts about a process that tell whether it runs in a sandbox, gathered from `/proc` (kept apart from the
/// decision so that the decision is tested on its own).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxFacts {
    /// Namespaces that differ from the supervisor's; `None` when one of them could not be read.
    pub other_namespaces: Option<Vec<&'static str>>,
    /// `Seccomp:` of `/proc/<pid>/status`: 0 none, 1 strict, 2 a filter.
    pub seccomp: Option<u8>,
    /// How many pids `NSpid:` lists: one per pid namespace the process is in, seen from `/proc`'s.
    pub pid_depth: Option<usize>,
    /// The `AppArmor` label (`/proc/<pid>/attr/current`), e.g. `unconfined` or `snap.code.code (enforce)`.
    pub apparmor: Option<String>,
    /// `/proc/<pid>/root/.flatpak-info` is there.
    pub flatpak: Option<bool>,
    /// A cgroup of the process names a Snap (`snap.<name>.`).
    pub snap: Option<bool>,
}

impl SandboxFacts {
    fn of(pid: i32) -> Self {
        let p = pid.to_string();
        let other_namespaces = SANDBOX_NAMESPACES
            .iter()
            .map(|ns| {
                let mine = namespace("self", ns)?;
                let theirs = namespace(&p, ns)?;
                Some((mine != theirs).then_some(*ns))
            })
            .collect::<Option<Vec<_>>>()
            .map(|v| v.into_iter().flatten().collect());
        let seccomp = status_field(&p, "Seccomp").and_then(|v| v.parse().ok());
        let pid_depth = status_field(&p, "NSpid").map(|v| v.split_whitespace().count());
        let apparmor = std::fs::read_to_string(format!("/proc/{p}/attr/apparmor/current"))
            .or_else(|_| std::fs::read_to_string(format!("/proc/{p}/attr/current")))
            .ok()
            .map(|s| s.trim_end_matches(['\0', '\n']).trim().to_owned());
        let flatpak = match std::fs::symlink_metadata(format!("/proc/{p}/root/.flatpak-info")) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        };
        let snap = std::fs::read_to_string(format!("/proc/{p}/cgroup"))
            .ok()
            .map(|c| c.lines().any(|l| l.contains("/snap.")));
        Self {
            other_namespaces,
            seccomp,
            pid_depth,
            apparmor,
            flatpak,
            snap,
        }
    }

    /// Sandboxed when any fact says so against the supervisor's own (`own`): a mark the supervisor has itself — it
    /// runs in a container, under a seccomp filter, in the same Flatpak — tells nothing about the peer. Not
    /// sandboxed only when the namespaces and the seccomp mode could be read and none of the facts says so;
    /// otherwise the state "cannot tell".
    pub fn decide(&self, own: &SandboxFacts) -> Option<bool> {
        let enforced = |label: Option<&str>| label.is_some_and(|l| l.ends_with("(enforce)"));
        let confined_by_apparmor =
            enforced(self.apparmor.as_deref()) && self.apparmor != own.apparmor;
        let gained =
            |theirs: Option<bool>, mine: Option<bool>| theirs == Some(true) && mine == Some(false);
        let marked = self
            .other_namespaces
            .as_ref()
            .is_some_and(|v| !v.is_empty())
            || (self.seccomp.is_some_and(|m| m > 0) && own.seccomp == Some(0))
            || self
                .pid_depth
                .zip(own.pid_depth)
                .is_some_and(|(t, m)| t > m)
            || confined_by_apparmor
            || gained(self.flatpak, own.flatpak)
            || gained(self.snap, own.snap);
        if marked {
            Some(true)
        } else if self.other_namespaces.is_some() && self.seccomp.is_some() {
            Some(false)
        } else {
            None
        }
    }
}

/// Whether the process behind `token` runs in a sandbox, from what `/proc` shows about it ([`SandboxFacts`]).
/// `None` when it cannot tell — `/proc` hides the process, or the pid now belongs to another process than the one
/// that connected (its start time changed).
pub fn sandboxed(token: AuditToken) -> Option<bool> {
    let facts = SandboxFacts::of(token.pid);
    let same = token.start_time.is_some() && start_time(token.pid) == token.start_time;
    if !same {
        return None;
    }
    facts.decide(own_facts())
}

/// The supervisor's own facts, read once: they do not change while it runs.
fn own_facts() -> &'static SandboxFacts {
    static OWN: std::sync::OnceLock<SandboxFacts> = std::sync::OnceLock::new();
    OWN.get_or_init(|| SandboxFacts::of(i32::try_from(std::process::id()).unwrap_or(0)))
}

/// Whether sandbox detection is available on this system: `/proc` shows this process's namespaces and status.
pub fn sandbox_detection_available() -> bool {
    namespace("self", "mnt").is_some() && status_field("self", "Seccomp").is_some()
}

/// The executable of a running process (`/proc/<pid>/exe`). A deleted or replaced executable reads with
/// ` (deleted)` after its path, which then matches no file.
pub fn process_path(pid: i32) -> Option<PathBuf> {
    if pid <= 0 {
        return None;
    }
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))
}

/// The type of the file system of `path` (`statfs`, `f_type`).
fn fs_type(path: &Path) -> io::Result<i64> {
    let c = c_path(path)?;
    // SAFETY: `statfs` is plain data; zeroed is a valid value that the call overwrites.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is NUL-terminated and `st` is writable.
    let rc = unsafe { libc::statfs(c.as_ptr(), &raw mut st) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    #[allow(clippy::useless_conversion, clippy::unnecessary_cast)]
    // the type of `f_type` differs by architecture
    Ok(st.f_type as i64)
}

/// File systems that reach another machine, where file events (inotify) do not see changes made elsewhere: NFS, SMB
/// and CIFS, AFS, Coda, NCP, 9P, Ceph, Lustre, `OrangeFS`, `GlusterFS` and every FUSE file system (sshfs and rclone among
/// them; a local one such as ntfs-3g is counted with them, the cautious side).
const NETWORK_FS: &[i64] = &[
    0x6969,      // NFS
    0x517B,      // SMB
    0xFE53_4D42, // SMB2
    0xFF53_4D42, // CIFS
    0x5346_414F, // AFS
    0x6B41_4653, // kAFS
    0x7375_7245, // Coda
    0x564C,      // NCP
    0x0102_1997, // 9P
    0x00C3_6400, // Ceph
    0x0BD0_0BD0, // Lustre
    0x2011_1018, // OrangeFS
    0x6573_5546, // FUSE (GlusterFS too)
];

/// Whether `path` is on a local volume: file events, and so history, need one. Linux has no flag for it: the file
/// system's type decides ([`NETWORK_FS`]).
pub fn is_local_volume(path: &Path) -> io::Result<bool> {
    let t = fs_type(path)?;
    Ok(!NETWORK_FS.contains(&(t & 0xFFFF_FFFF)))
}

/// The bytes free for this user on the volume of `path` (`f_bavail × f_frsize` of `statvfs`).
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let c = c_path(path)?;
    // SAFETY: `statvfs` is plain data; zeroed is a valid value that the call overwrites.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is NUL-terminated and `st` is writable.
    let rc = unsafe { libc::statvfs(c.as_ptr(), &raw mut st) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    #[allow(clippy::useless_conversion)]
    // `c_ulong` and `fsblkcnt_t` are `u64` on 64-bit Linux, `u32` elsewhere
    Ok(u64::from(st.f_bavail).saturating_mul(u64::from(st.f_frsize)))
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

/// File systems whose names are not case-sensitive: FAT, exFAT, NTFS (both drivers), HFS+.
const CASE_INSENSITIVE_FS: &[i64] = &[
    0x4D44,      // FAT
    0x2011_BAB0, // exFAT
    0x5346_544E, // NTFS (ntfs-3g reports FUSE)
    0x7366_746E, // ntfs3
    0x482B,      // HFS+
];
/// File systems where the server decides (SMB and CIFS): the answer is "cannot tell".
const CASE_UNKNOWN_FS: &[i64] = &[0x517B, 0xFE53_4D42, 0xFF53_4D42];
/// `FS_CASEFOLD_FL` of `FS_IOC_GETFLAGS`: a folder of ext4 or F2FS whose names are folded.
const FS_CASEFOLD_FL: c_int = 0x4000_0000;

/// Whether names on the volume of `path` are case-sensitive; `None` when the system cannot tell. Linux has no query
/// for it: the file system's type, and for a folder the casefold flag ext4 and F2FS can set on it.
pub fn case_sensitive(path: &Path) -> Option<bool> {
    let t = fs_type(path).ok()? & 0xFFFF_FFFF;
    if CASE_INSENSITIVE_FS.contains(&t) {
        return Some(false);
    }
    if CASE_UNKNOWN_FS.contains(&t) {
        return None;
    }
    if let Ok(file) = open_read_nofollow(path) {
        let mut flags: c_int = 0;
        // SAFETY: `FS_IOC_GETFLAGS` writes one `int` into `flags`, which is writable; the descriptor is open.
        let rc = unsafe { libc::ioctl(file.as_raw_fd(), libc::FS_IOC_GETFLAGS, &raw mut flags) };
        if rc == 0 && flags & FS_CASEFOLD_FL != 0 {
            return Some(false);
        }
    }
    Some(true)
}

/// Sets the file creation mask of the process (inherited by the server) and returns the previous one.
pub fn set_umask(mask: u16) -> u16 {
    // SAFETY: `umask` cannot fail.
    let previous = unsafe { libc::umask(libc::mode_t::from(mask)) };
    u16::try_from(previous & 0o7777).unwrap_or(0o7777)
}

/// Marks every descriptor above 2 close-on-exec: whatever the process inherited (from `systemd --user`, a terminal,
/// a test runner) is not passed on to the server or any other child. Called first thing at start.
pub fn close_inherited_on_exec() {
    devtab_fds::mark_all_above_stderr_close_on_exec();
}

/// Makes the child of `command` get only descriptors 0–2 (S19): in the child, after fork and before exec, every
/// descriptor above 2 is marked close-on-exec, so exec closes it.
///
/// On Linux the standard library makes its pipes, sockets and accepted connections close-on-exec at once (`pipe2`,
/// `SOCK_CLOEXEC`, `accept4`), so the race macOS has does not arise from them; the sweep still covers a descriptor
/// any other code made without the flag. It is one system call (`close_range`), in the crate `devtab_fds`, the same
/// sweep `devtab-git` makes before it execs the server's git.
pub fn pass_only_standard_descriptors(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;
    // SAFETY: the closure runs in the child between fork and exec, where the process has one thread and only
    // async-signal-safe calls may be made: `syscall(SYS_close_range)`, and on an old kernel `getdtablesize` and
    // `fcntl`.
    unsafe {
        command.pre_exec(|| {
            devtab_fds::mark_all_above_stderr_close_on_exec();
            Ok(())
        });
    }
}

/// The number of threads of this process (`Threads:` of `/proc/self/status`).
pub fn thread_count() -> Option<u32> {
    status_field("self", "Threads")?.parse().ok()
}

/// The variables the system sets in every process for itself and that [`replace_environment`] keeps: none on Linux.
pub const SYSTEM_VARIABLES: &[&str] = &[];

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

/// The current folder of a running process of this user (`/proc/<pid>/cwd`).
pub fn process_cwd(pid: i32) -> Option<PathBuf> {
    if pid <= 0 {
        return None;
    }
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// Whether a running process of this user has a controlling terminal (`tty_nr`, field 7 of `/proc/<pid>/stat`).
pub fn has_controlling_tty(pid: i32) -> Option<bool> {
    let tty: i64 = stat_fields(pid)?.get(7 - 3)?.parse().ok()?;
    Some(tty != 0)
}

/// The system's own bash when it reads no `ENV` in an interactive shell: Linux's bash reads it in POSIX mode.
pub const SYSTEM_BASH_WITHOUT_ENV: Option<&str> = None;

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
pub const PLATFORM: &str = "linux";

/// The Trash: none in this version, as on macOS (see `sys::trash`): `file.delete` answers `trash-unavailable`.
pub fn trash() -> Option<std::sync::Arc<dyn super::Trash>> {
    None
}

/// The system's folders that never hold a project or a trusted folder (§5.2, §3.7). The rules that use them are in
/// `policy::roots` and `policy::locations`.
pub mod folders {
    /// Folders under the home folder that never hold a project, nor are trusted, nor anything inside them: the
    /// configuration, the applications' data and caches (Linux's `Library`), and the secret folders.
    pub const PRIVATE_IN_HOME: &[&str] = &[
        ".config",
        ".local/share",
        ".local/state",
        ".cache",
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
        ".pki",
        ".password-store",
        ".mozilla",
    ];
    /// Folders under the home folder that are never trusted themselves (they are synced, downloads land in them);
    /// a folder inside them can be. The English names of the XDG user folders: a desktop in another language names
    /// them in it (`~/.config/user-dirs.dirs`), and those are not known here.
    pub const SYNCED_IN_HOME: &[&str] = &["Desktop", "Documents", "Downloads"];
    /// System folders that never hold a project.
    pub const SYSTEM_WITHOUT_PROJECTS: &[&str] = &[
        "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/boot", "/dev",
        "/proc", "/sys", "/run", "/snap",
    ];
    /// System folders that are never trusted, nor anything inside them (unless the home folder itself is inside
    /// one).
    pub const SYSTEM_NEVER_TRUSTED: &[&str] = &[
        "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/boot", "/dev",
        "/proc", "/sys", "/run", "/snap", "/var", "/tmp", "/opt", "/srv", "/root",
    ];
    /// The folder of all the accounts' home folders.
    pub const HOMES: &str = "/home";
    /// The folder where other volumes are mounted for the person (udisks2 on Debian and Ubuntu; Fedora and Arch use
    /// `/run/media`, which is under `/run`, never trusted).
    pub const VOLUMES: &str = "/media";
    /// The `PATH` of the companion's git and the hooks it runs when no environment was captured (§6.3).
    pub const DEFAULT_TOOL_PATH: &[&str] = &[
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/local/sbin",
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
        ".local/share/keyrings",
        ".password-store",
        ".pki",
        ".netrc",
        ".git-credentials",
        // The browsers' data folders.
        ".config/google-chrome",
        ".config/google-chrome-beta",
        ".config/google-chrome-unstable",
        ".config/chromium",
        ".config/BraveSoftware",
        ".config/microsoft-edge",
        ".config/vivaldi",
        ".mozilla",
        ".config/mozilla",
        // Flatpak's and Snap's applications keep their data (browsers' profiles among it) here.
        ".var/app",
        "snap",
    ];
    /// Files under the home folder that run by themselves (a shell's start-up files, a graphical session's, git's
    /// configuration): an open file that is one of them is marked `executes`.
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
        ".bash_aliases",
        ".profile",
        ".xprofile",
        ".xsessionrc",
        ".xinitrc",
        ".gitconfig",
        ".config/git/config",
    ];
    /// Folders under the home folder whose files run by themselves (autostart entries, user units, the session's
    /// environment, desktop entries, the fish configuration): an open file inside one is marked `executes`.
    pub const EXECUTES_FOLDERS_IN_HOME: &[&str] = &[
        ".config/autostart",
        ".config/systemd/user",
        ".config/environment.d",
        ".config/fish",
        ".config/plasma-workspace/env",
        ".local/share/applications",
    ];
}

/// Where the Chromium browsers keep their data folders and executables. Every answer is built from the roots it is
/// given, so tests use fake trees; nothing here looks at the system by itself.
pub mod browsers {
    use devtab_companion_api::admin::BrowserKind;
    use std::path::{Path, PathBuf};

    /// How the profile folders are found: by the data folder's listing (a listing refused is looked into by name).
    pub const PROFILE_SEARCH: crate::sys::ProfileSearch = crate::sys::ProfileSearch::List;
    /// Who keeps a data folder closed, as a sentence names it.
    pub const CLOSED_BY: &str = devtab_companion_api::platform::DATA_CLOSED_BY;

    /// A browser's data folder (the one holding `Local State` and the profile folders), relative to the home folder.
    pub fn data_in_home(kind: BrowserKind) -> &'static str {
        match kind {
            BrowserKind::Chrome => ".config/google-chrome",
            BrowserKind::Edge => ".config/microsoft-edge",
            BrowserKind::Brave => ".config/BraveSoftware/Brave-Browser",
            BrowserKind::Vivaldi => ".config/vivaldi",
            BrowserKind::Chromium => ".config/chromium",
            BrowserKind::Firefox => devtab_companion_api::platform::FIREFOX_DATA_IN_HOME[0],
        }
    }

    /// The browser's start command, relative to a folder of executables: the name the vendors' packages (deb,
    /// rpm) install. Chromium is `chromium` in Debian, Ubuntu's own package is a Snap (not supported) and Fedora
    /// names it `chromium-browser`, which is not looked for.
    pub fn executable_in_apps(kind: BrowserKind) -> &'static str {
        match kind {
            BrowserKind::Chrome => "google-chrome-stable",
            BrowserKind::Edge => "microsoft-edge-stable",
            BrowserKind::Brave => "brave-browser",
            BrowserKind::Vivaldi => "vivaldi-stable",
            BrowserKind::Chromium => "chromium",
            BrowserKind::Firefox => "firefox",
        }
    }

    /// The browser's desktop entry (its desktop file id): what stands on Linux for the bundle identifier the helper
    /// of "Open With" yields its activation to (data shared with the menu bar program: `platform::browser_bundle_id`).
    pub fn bundle_id(kind: BrowserKind) -> &'static str {
        devtab_companion_api::platform::browser_bundle_id(kind)
    }

    /// The folders searched for a browser's start command: `/usr/bin`, `/usr/local/bin`. A debug build (the tests,
    /// the development passes) takes them from `DEVTAB_APPLICATIONS` (folders separated by `:`) when it is set, so
    /// that it never looks at the machine's own.
    pub fn applications(_home: &Path) -> Vec<PathBuf> {
        if cfg!(debug_assertions)
            && let Some(list) = crate::env::inherited::var_os("DEVTAB_APPLICATIONS")
        {
            return std::env::split_paths(&list)
                .filter(|p| p.is_absolute())
                .collect();
        }
        vec![PathBuf::from("/usr/bin"), PathBuf::from("/usr/local/bin")]
    }
}

/// Starts a browser executable with `args`, each one argument (no shell), in a process group of its own, with no
/// stdin, stdout or stderr and `/` as its folder; the supervisor does not wait for it (a thread reaps it). A browser
/// already running takes the command line over and the started process exits at once. The browser needs the
/// graphical session's `DISPLAY` or `WAYLAND_DISPLAY` ([`persons_environment`]). It stays when the companion ends
/// ([`Scope`]).
pub fn launch(exe: &Path, args: &[String]) -> io::Result<u32> {
    start_detached(&Surroundings::now(), exe, args, "browser-reaper")
}

type Vars = Vec<(std::ffi::OsString, std::ffi::OsString)>;

/// What a program of the person's is started in: its environment, and a scope of its own when it needs one.
struct Surroundings {
    vars: Vars,
    scope: Option<Scope>,
}

impl Surroundings {
    /// Asked anew for each program: after another log-in the display is another.
    fn now() -> Self {
        let vars = persons_environment();
        let scope = Scope::needed(&vars);
        Self { vars, scope }
    }
}

/// The environment of what the companion starts for the person: the one `devtabd` was started with, and, when the
/// service manager started it, what `systemd --user` has now over it, as if the companion had just been restarted.
/// The unit starts at log-in, before the desktop gives the manager `DISPLAY`, `WAYLAND_DISPLAY` and the rest: the
/// kept environment has none of them until the next restart. Its values are the person's, keys among them: they are
/// never logged or told.
pub fn persons_environment() -> Vars {
    let kept = crate::env::inherited::vars();
    if !started_by_service_manager() {
        return kept;
    }
    let busctl = super::stand_in("DEVTAB_BUSCTL")
        .or_else(|| super::find_program("busctl", &PROGRAM_FOLDERS.map(PathBuf::from)));
    match busctl.and_then(|busctl| managers_environment(&busctl, &kept, MANAGER_PATIENCE)) {
        Some(now) => with_managers(kept, now),
        None => kept,
    }
}

/// How long `systemd --user` is asked for its environment; past this the kept one stands.
const MANAGER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// The environment `systemd --user` gives a unit it starts now: its property `Environment`, through `busctl`, whose
/// JSON has each value as it is (`systemctl show-environment` quotes some for a shell). `None` when it does not
/// answer, or not in this shape; an entry that is not `NAME=value` is left out.
fn managers_environment(
    busctl: &Path,
    kept: &[(std::ffi::OsString, std::ffi::OsString)],
    patience: std::time::Duration,
) -> Option<Vars> {
    let mut command = command_in(None, kept, busctl);
    command
        .args(["--user", "--json=short", "get-property"])
        .args(["org.freedesktop.systemd1", "/org/freedesktop/systemd1"])
        .args(["org.freedesktop.systemd1.Manager", "Environment"])
        .stdout(std::process::Stdio::piped());
    let answer = output_within(&mut command, "environment-reaper", patience).ok()??;
    if !answer.status.success() {
        return None;
    }
    let answer: serde_json::Value = serde_json::from_slice(&answer.stdout).ok()?;
    let entries = answer.get("data")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|entry| entry.as_str()?.split_once('='))
            .filter(|(name, value)| !name.is_empty() && !value.contains('\0'))
            .map(|(name, value)| (name.into(), value.into()))
            .collect(),
    )
}

/// `now` over `kept`. The two names of the display go together: with one of them in `now`, one that is not there is a
/// display of an earlier session and goes; with none, both stay as kept.
fn with_managers(mut kept: Vars, now: Vars) -> Vars {
    let display = |name: &std::ffi::OsStr| name == "DISPLAY" || name == "WAYLAND_DISPLAY";
    let shows = super::graphical_session(&now);
    kept.retain(|(name, _)| {
        if display(name) {
            !shows
        } else {
            now.iter().all(|(n, _)| n != name)
        }
    });
    kept.extend(
        now.into_iter()
            .filter(|(name, value)| !display(name) || !value.is_empty()),
    );
    kept
}

/// The way a program of the person's (a browser, what `xdg-open` opens) is started so that it outlives the
/// companion: `systemd-run --scope` moves itself into a scope of its own and becomes the program, with the same pid,
/// environment and exit. systemd ends every process of a unit's cgroup with the unit, whatever its process group: a
/// browser started there closed with all its tabs when the companion stopped, failed or restarted after an update.
/// What belongs to the companion (shells, git, language servers) stays in the unit and ends with it.
struct Scope {
    runner: PathBuf,
    options: &'static [&'static str],
}

/// The options of `systemd-run`: with the last one a `${NAME}` in an argument (a file's name) stays as it is; systemd
/// has it since 254, and without it later versions put the variable's value there.
const SCOPE_OPTIONS: &[&str] = &[
    "--user",
    "--scope",
    "--collect",
    "--quiet",
    "--expand-environment=no",
];

/// The same for a systemd before 254, which leaves a scope's arguments alone and knows no such option.
const SCOPE_OPTIONS_BEFORE_254: &[&str] = &["--user", "--scope", "--collect", "--quiet"];

/// How long a scope is tried for. systemd answers in milliseconds; past this the program is started without one.
const SCOPE_PATIENCE: std::time::Duration = std::time::Duration::from_secs(5);

impl Scope {
    /// `None`: the service manager did not start the companion (a terminal did, and nothing ends its children), or
    /// no scope can be made here; the program is then started directly. A debug build takes `systemd-run` from
    /// `DEVTAB_SYSTEMD_RUN` when it is set.
    fn needed(vars: &[(std::ffi::OsString, std::ffi::OsString)]) -> Option<Self> {
        if !started_by_service_manager() {
            return None;
        }
        let runner = super::stand_in("DEVTAB_SYSTEMD_RUN")
            .or_else(|| super::find_program("systemd-run", &PROGRAM_FOLDERS.map(PathBuf::from)))?;
        Self::tried(&runner, vars, SCOPE_PATIENCE)
    }

    /// The scope that `true` ran in. It is tried before the program and not told from the program's exit: a 1 of
    /// `systemd-run` (no scope, nothing started) looks like a 1 of the program, and starting again on it could open
    /// a browser twice.
    fn tried(
        runner: &Path,
        vars: &[(std::ffi::OsString, std::ffi::OsString)],
        patience: std::time::Duration,
    ) -> Option<Self> {
        for options in [SCOPE_OPTIONS, SCOPE_OPTIONS_BEFORE_254] {
            let scope = Self {
                runner: runner.to_owned(),
                options,
            };
            let mut command = command_in(Some(&scope), vars, Path::new("true"));
            match output_within(&mut command, "scope-reaper", patience) {
                Ok(Some(tried)) if tried.status.success() => return Some(scope),
                Ok(Some(_)) => {}
                // It did not answer, or did not start: other options change nothing.
                Ok(None) | Err(_) => return None,
            }
        }
        None
    }
}

/// `program`, in `scope` when there is one: a process group of its own, `vars` as its whole environment, `/` as its
/// folder and no stdin, stdout or stderr. Its arguments are added after.
fn command_in(
    scope: Option<&Scope>,
    vars: &[(std::ffi::OsString, std::ffi::OsString)],
    program: &Path,
) -> std::process::Command {
    let mut command = match scope {
        Some(scope) => {
            let mut command = std::process::Command::new(&scope.runner);
            command.args(scope.options).arg("--").arg(program);
            command
        }
        None => std::process::Command::new(program),
    };
    new_process_group(&mut command);
    command
        .env_clear()
        .envs(vars.iter().map(|(name, value)| (name, value)))
        .current_dir("/")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

/// Starts `command` and waits up to `patience` for its exit, with what it wrote when its stdout is a pipe; `None` when
/// it still runs then (a thread named `reaper` reaps it when it exits).
fn output_within(
    command: &mut std::process::Command,
    reaper: &str,
    patience: std::time::Duration,
) -> io::Result<Option<std::process::Output>> {
    let child = command.spawn()?;
    let (tell, exit) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name(reaper.into())
        .spawn(move || {
            let _ = tell.send(child.wait_with_output());
        })?;
    match exit.recv_timeout(patience) {
        Ok(output) => output.map(Some),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(None),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(io::Error::other("the thread that waits is gone"))
        }
    }
}

/// Starts `program` with `args`, each one argument (no shell), as [`command_in`] says; not waited for beyond its start
/// (a thread named `reaper` reaps it).
fn start_detached<A: AsRef<std::ffi::OsStr>>(
    around: &Surroundings,
    program: &Path,
    args: &[A],
    reaper: &str,
) -> io::Result<u32> {
    let mut child = command_in(around.scope.as_ref(), &around.vars, program)
        .args(args)
        .spawn()?;
    let pid = child.id();
    let _ = std::thread::Builder::new()
        .name(reaper.into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(pid)
}

/// The folders `xdg-open` and `systemd-run` are looked for in: those of a browser's start command.
const PROGRAM_FOLDERS: [&str; 2] = ["/usr/bin", "/usr/local/bin"];

/// What starts the file manager, the browser or the default program: the debug build's stand-in `variable` names,
/// else `xdg-open` (from `/usr/bin` or `/usr/local/bin`), which needs the graphical session's `DISPLAY` or
/// `WAYLAND_DISPLAY` in `vars` — as a browser does.
fn opener(
    variable: &str,
    vars: &[(std::ffi::OsString, std::ffi::OsString)],
) -> Result<PathBuf, super::Unavailable> {
    let folders: Vec<PathBuf> = PROGRAM_FOLDERS.iter().map(PathBuf::from).collect();
    pick_opener(super::stand_in(variable), vars, &folders)
}

/// [`opener`]'s choice, from what it found: a stand-in first; else `xdg-open` in one of `folders`, when `vars` have
/// a graphical session; else none (`NoOpener`).
fn pick_opener(
    stand_in: Option<PathBuf>,
    vars: &[(std::ffi::OsString, std::ffi::OsString)],
    folders: &[PathBuf],
) -> Result<PathBuf, super::Unavailable> {
    if let Some(stand_in) = stand_in {
        return Ok(stand_in);
    }
    if !super::graphical_session(vars) {
        return Err(super::Unavailable::NoOpener);
    }
    super::find_program("xdg-open", folders).ok_or(super::Unavailable::NoOpener)
}

/// How long `xdg-open` is waited for. On the desktops it knows it hands the argument over (`gio open`, `kde-open`)
/// and exits at once; on another it runs the program itself and exits only when that does: past this, the program
/// counts as started.
const OPENER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// `xdg-open`'s exit when it has no way to open its argument ("no method available"): no program for the type.
const XDG_OPEN_IMPOSSIBLE: i32 = 3;

/// What `xdg-open`'s exit says: 0 started, 3 no program for the type, anything else (a missing file, a desktop that
/// refused, a signal) failed.
fn opener_outcome(code: Option<i32>) -> Result<(), super::Unavailable> {
    match code {
        Some(0) => Ok(()),
        Some(XDG_OPEN_IMPOSSIBLE) => Err(super::Unavailable::NoAssociation),
        _ => Err(super::Unavailable::Failed),
    }
}

/// Runs `program` with its one argument as [`command_in`] says and waits up to `patience` for its exit, as `open` is
/// waited for on macOS: [`opener_outcome`]. Still running then, it counts as started and is reaped when it exits.
fn run_opener(
    around: &Surroundings,
    program: &Path,
    argument: &std::ffi::OsStr,
    patience: std::time::Duration,
) -> Result<(), super::Unavailable> {
    let mut command = command_in(around.scope.as_ref(), &around.vars, program);
    match output_within(command.arg(argument), "opener-reaper", patience) {
        Ok(Some(ended)) => opener_outcome(ended.status.code()),
        Ok(None) => Ok(()),
        Err(_) => Err(super::Unavailable::Failed),
    }
}

/// What `xdg-open` is given to show `path` in the file manager: the folder itself, or a file's folder (selecting a
/// file needs the file manager's D-Bus interface, which `xdg-open` does not use).
fn reveal_argument(path: &Path, folder: bool) -> &Path {
    if folder {
        path
    } else {
        path.parent().unwrap_or(path)
    }
}

/// Shows `path` (canonical, existing) in the file manager: `xdg-open <folder>`.
pub fn reveal(path: &Path) -> Result<(), super::Unavailable> {
    let folder = std::fs::metadata(path).is_ok_and(|m| m.is_dir());
    let around = Surroundings::now();
    let program = opener("DEVTAB_REVEALER", &around.vars)?;
    run_opener(
        &around,
        &program,
        reveal_argument(path, folder).as_os_str(),
        OPENER_PATIENCE,
    )
}

/// Opens an `http` or `https` address (checked by the caller) in the default browser: `xdg-open <address>`.
pub fn open_address(url: &str) -> Result<(), super::Unavailable> {
    let around = Surroundings::now();
    let program = opener("DEVTAB_URL_OPENER", &around.vars)?;
    run_opener(
        &around,
        &program,
        std::ffi::OsStr::new(url),
        OPENER_PATIENCE,
    )
}

/// Hands a file (canonical, existing) to the default program for its type: `xdg-open <file>`. What runs is the
/// desktop's choice.
pub fn open_file(path: &Path) -> Result<(), super::Unavailable> {
    let around = Surroundings::now();
    let program = opener("DEVTAB_FILE_OPENER", &around.vars)?;
    run_opener(&around, &program, path.as_os_str(), OPENER_PATIENCE)
}

/// The system's entries "Open With" and links: on Linux a folder of the companion's under the person's applications
/// folder (`~/.local/share/applications`), holding the desktop entry and the helper `devtab-open`, and the desktop
/// database (`update-desktop-database`) that tells the desktops which entries open which types and schemes. Every
/// path is built from the roots given; nothing here looks at the system by itself but [`DesktopDatabase`], which
/// tests never use.
pub mod integration {
    use std::io;
    use std::path::{Path, PathBuf};

    /// The folder of "Open With" (it becomes the prefix of its desktop file id, `dev.devtab.open-…`), its identifier
    /// (the desktop entry's `X-DevTab-Id`) and the helper inside it.
    pub const OPEN_WITH_ITEM: &str = "dev.devtab.open";
    pub const OPEN_WITH_ID: &str = "dev.devtab.open";
    pub const HELPER_IN_ITEM: &str = "devtab-open";
    /// The folder of links: the same helper, its desktop entry declaring only the scheme `devtab`.
    pub const LINK_ITEM: &str = "dev.devtab.link";
    pub const LINK_ID: &str = "dev.devtab.link";
    /// Where `on` puts them, relative to the home folder: the person's applications folder, which every desktop
    /// reads (XDG desktop entries; a folder inside it is read too).
    pub const PLACE_IN_HOME: &str = ".local/share/applications";
    /// The folder next to `devtabd` that holds the assembled helpers. Desktops read only the applications folders,
    /// so nothing finds them there before `devtab integrate on`.
    pub const ASSEMBLED_IN: &str = "helpers";
    /// Whether `devtab init` copies a placed helper again when it is not the build next to `devtabd`: yes. The placed
    /// desktop entry is not the assembled one, so the build's entry is compared as placing would write it
    /// ([`placed_entry`]); the copy is registered again, which runs `update-desktop-database` as `on` does.
    pub const COPIED_AGAIN_BY_INIT: bool = true;
    /// What the registrar writes into a placed item: nothing here.
    pub const REGISTRAR_NOTES: &[&str] = &[];
    /// The desktop entry's file name inside an item's folder.
    pub const ENTRY_IN_ITEM: &str = "devtab.desktop";

    /// The identifier an item declares (`X-DevTab-Id=` of its desktop entry), read without following a symlink;
    /// `None` when there is none or the folder or the entry is a symlink.
    pub fn item_id(item: &Path) -> Option<String> {
        if !std::fs::symlink_metadata(item).is_ok_and(|m| m.file_type().is_dir()) {
            return None;
        }
        let entry = item.join(ENTRY_IN_ITEM);
        if !std::fs::symlink_metadata(&entry)
            .is_ok_and(|m| m.file_type().is_file() && m.len() < 1 << 20)
        {
            return None;
        }
        let text = std::fs::read_to_string(entry).ok()?;
        text.lines()
            .find_map(|l| l.strip_prefix("X-DevTab-Id="))
            .map(|v| v.trim().to_owned())
    }

    /// The desktop database: `update-desktop-database <applications folder>` after an entry is placed or removed
    /// (it rewrites `mimeinfo.cache`, which "Open With" menus read), and that cache to see whether the system knows
    /// an entry. Only a release build uses it (`crate::integration::RealIntegration`); no test, and no development
    /// pass, ever does.
    pub struct DesktopDatabase;

    impl DesktopDatabase {
        fn update(applications: &Path) -> io::Result<()> {
            let mut command = std::process::Command::new("update-desktop-database");
            super::pass_only_standard_descriptors(&mut command);
            let status = crate::env::inherited::restore(&mut command)
                .arg(applications)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|e| {
                    io::Error::other(format!(
                        "update-desktop-database cannot be run ({e}): the package desktop-file-utils has it"
                    ))
                })?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "update-desktop-database ended with {status}"
                )))
            }
        }

        /// The applications folder an item's folder is in.
        fn applications_of(item: &Path) -> io::Result<&Path> {
            item.parent()
                .ok_or_else(|| io::Error::other("the item has no folder"))
        }

        /// The desktop file id of an item's entry: its path below the applications folder, `/` made `-`.
        fn file_id(item: &Path) -> Option<String> {
            let name = item.file_name()?.to_str()?;
            Some(format!("{name}-{ENTRY_IN_ITEM}"))
        }
    }

    impl super::super::Registrar for DesktopDatabase {
        fn register(&self, item: &Path) -> io::Result<()> {
            Self::update(Self::applications_of(item)?)
        }

        fn unregister(&self, item: &Path) -> io::Result<()> {
            Self::update(Self::applications_of(item)?)
        }

        fn known(&self, item: &Path) -> Option<bool> {
            let id = Self::file_id(item)?;
            let cache =
                std::fs::read_to_string(Self::applications_of(item).ok()?.join("mimeinfo.cache"))
                    .ok()?;
            Some(cache.lines().any(|l| {
                l.split_once('=')
                    .is_some_and(|(_, ids)| ids.split(';').any(|e| e == id))
            }))
        }

        fn scheme_handlers(&self, scheme: &str) -> Option<Vec<String>> {
            let output = std::process::Command::new("xdg-mime")
                .args(["query", "default", &format!("x-scheme-handler/{scheme}")])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()?;
            let text = String::from_utf8(output.stdout).ok()?;
            Some(
                text.split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
            )
        }

        /// A handler is a desktop file id (`xdg-mime` names the default so): the companion's own when it is the id
        /// of the entry inside `item`, the folder `devtab integrate on url` placed (`dev.devtab.link-devtab.desktop`),
        /// never the identifier the entry declares.
        fn is_own_handler(&self, handler: &str, item: &Path, _id: &str) -> bool {
            Self::file_id(item).is_some_and(|own| handler == own)
        }
    }

    /// The system's registrar.
    pub fn registrar() -> std::sync::Arc<dyn super::super::Registrar> {
        std::sync::Arc::new(DesktopDatabase)
    }

    /// The executable of the item `item`.
    pub fn helper_in(item: &Path) -> PathBuf {
        item.join(HELPER_IN_ITEM)
    }

    /// Makes the desktop entry of the copy `copy` of an item start the helper where the item will be, `placed`: its
    /// `Exec=` lines name the helper by its absolute path, and an `Icon=` of a file inside the item names that file
    /// by its absolute path (a desktop entry cannot name a path relative to itself). Called on the copy before it
    /// takes the item's place, and before it is registered.
    pub fn finish_placed(copy: &Path, placed: &Path) -> io::Result<()> {
        let entry = copy.join(ENTRY_IN_ITEM);
        let text = std::fs::read_to_string(&entry)?;
        std::fs::write(&entry, placed_entry(&text, placed)?)
    }

    /// The text of the desktop entry `text` of an assembled item once placed at `placed` ([`finish_placed`]): what
    /// `devtab init` compares a placed entry with.
    pub fn placed_entry(text: &str, placed: &Path) -> io::Result<String> {
        let helper = helper_in(placed);
        let helper = helper
            .to_str()
            .ok_or_else(|| io::Error::other("the helper's path is not UTF-8"))?;
        if helper.contains(|c: char| c.is_whitespace() || "\"'\\$`%".contains(c)) {
            return Err(io::Error::other(
                "the helper's path holds a space or a character a desktop entry would have to quote",
            ));
        }
        Ok(text
            .lines()
            .map(|l| {
                if let Some(rest) = l.strip_prefix("Exec=") {
                    let args = rest.split_once(' ').map_or("", |(_, a)| a);
                    format!("Exec={helper} {args}\n")
                } else if let Some(icon) = l.strip_prefix("Icon=").filter(|i| !i.contains('/')) {
                    format!("Icon={}\n", placed.join(icon).display())
                } else {
                    format!("{l}\n")
                }
            })
            .collect())
    }
}

/// The messages for the person nobody has taken yet, and when they were last asked for.
struct Mailbox {
    waiting: Vec<(std::time::Instant, String, String)>,
    asked: Option<std::time::Instant>,
}

static MAILBOX: std::sync::Mutex<Mailbox> = std::sync::Mutex::new(Mailbox {
    waiting: Vec::new(),
    asked: None,
});

/// A taker counts as there when it asked this recently.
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

/// Tells the person something outside the terminal. As on macOS, the message waits here for the companion's menu
/// bar program, which takes it with the request `menu-bar`; Linux has no menu bar program yet (the tray is D56 part
/// И5), so nothing takes it and the answer is `false`: not shown. The message still waits two minutes (the last
/// 20), and `devtab doctor` and the debug log show it.
pub fn notify(title: &str, body: &str) -> bool {
    let now = std::time::Instant::now();
    let mut m = mailbox();
    m.waiting.push((now, title.to_owned(), body.to_owned()));
    let over = m.waiting.len().saturating_sub(MAX_WAITING);
    m.waiting.drain(..over);
    m.asked
        .is_some_and(|asked| now.saturating_duration_since(asked) <= LISTENING)
}

/// The messages waiting for a taker, oldest first, taken: each is given once. Notes that a taker asked.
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

/// The messages waiting for a taker, oldest first, left in place.
pub fn recorded_notifications() -> Vec<(String, String)> {
    mailbox()
        .waiting
        .iter()
        .map(|(_, title, body)| (title.clone(), body.clone()))
        .collect()
}

/// Whether `systemd --user` started the supervisor as the companion's unit: `/proc/self/cgroup` names that unit's
/// cgroup (`…/dev.devtab.companion.service`). systemd puts a unit's processes there, and a process keeps its cgroup
/// when its parent ends: a companion started from a terminal stays in the terminal's (its scope, or the terminal's own
/// service), also once its shell is gone and the person's `systemd --user`, the session's subreaper, has taken it in.
/// Neither the parent's name (that subreaper is named `systemd` too) nor the environment tells it: systemd's
/// variables reach what its units start unless a program takes them out — `$MANAGERPID` a terminal the desktop
/// started, `$SYSTEMD_EXEC_PID` the shells of GNOME Terminal (which takes out `$INVOCATION_ID` and `$MANAGERPID`).
/// Only this process's own file is read. A debug build (the tests) reads the file that `DEVTAB_CGROUP` names instead,
/// when it is set.
pub fn started_by_service_manager() -> bool {
    let file = if cfg!(debug_assertions)
        && let Some(file) = crate::env::inherited::var_os("DEVTAB_CGROUP").map(PathBuf::from)
        && file.is_absolute()
    {
        file
    } else {
        PathBuf::from("/proc/self/cgroup")
    };
    std::fs::read_to_string(file).is_ok_and(|text| {
        in_unit_cgroup(
            &text,
            &devtab_companion_api::platform::agent_file_name(devtab_companion_api::LAUNCHD_LABEL),
        )
    })
}

/// Whether the text of a process's `cgroup` file puts it in the cgroup of the unit `unit`: the last part of a
/// hierarchy's path is the unit (the unified hierarchy's line `0::…`, or systemd's own of cgroup v1,
/// `1:name=systemd:…`).
fn in_unit_cgroup(text: &str, unit: &str) -> bool {
    text.lines()
        .filter_map(|line| line.splitn(3, ':').nth(2))
        .any(|path| path.rsplit('/').next() == Some(unit))
}

/// A pipe neither end of which is close-on-exec: what the tests of [`pass_only_standard_descriptors`] hold while
/// they start a child.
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

    /// Only a guard against a hang, never a measure of the machine's speed.
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

    /// A stand-in `systemd-run`: writes its options, one call a line, to `log`; exits 1 when one is `refused` (as a
    /// `systemd-run` does that knows no such option, or finds no systemd); else becomes the program after `--`.
    fn scope_runner(dir: &Path, name: &str, refused: &str) -> (PathBuf, PathBuf) {
        let (program, log) = (dir.join(name), dir.join(format!("{name}.log")));
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nn=0\nfor a in \"$@\"; do [ \"$a\" = -- ] && break; n=$((n+1)); done\n\
                 echo \"$*\" >> '{log}'\nwhile [ $n -gt 0 ]; do [ \"$1\" = '{refused}' ] && exit 1; shift; n=$((n-1)); done\n\
                 shift\nexec \"$@\"\n",
                log = log.display()
            ),
        )
        .unwrap();
        crate::sys::set_mode(&program, 0o755).unwrap();
        (program, log)
    }

    /// In a scope the program gets its arguments as they are, and its exit is read as without one.
    #[test]
    fn a_scope_changes_neither_the_arguments_nor_the_exit() {
        use crate::sys::Unavailable::{Failed, NoAssociation};
        let dir = std::env::temp_dir().join(format!("devtabd-scope-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (runner, log) = scope_runner(&dir, "systemd-run", "none refused");
        let scoped = Surroundings {
            scope: Scope::tried(&runner, &plain().vars, PATIENCE),
            ..plain()
        };
        assert!(scoped.scope.is_some());
        let (program, out) = stand_in(&dir, "program");
        let file = std::ffi::OsStr::new("/a/${HOME} -- $(b).txt");
        assert_eq!(run_opener(&scoped, &program, file, PATIENCE), Ok(()));
        assert_eq!(given(&out), ["/a/${HOME} -- $(b).txt"]);
        for (code, outcome) in [
            (0, Ok(())),
            (XDG_OPEN_IMPOSSIBLE, Err(NoAssociation)),
            (1, Err(Failed)),
        ] {
            assert_eq!(
                run_opener(&scoped, &exiting(&dir, code), file, PATIENCE),
                outcome,
                "{code}"
            );
        }
        let (browser, out) = stand_in(&dir, "browser");
        start_detached(&scoped, &browser, &["--a", "${B}"], "test-reaper").unwrap();
        assert_eq!(given(&out), ["--a", "${B}"]);
        // One trial, then one call for each program.
        let calls = std::fs::read_to_string(&log).unwrap();
        let options = "--user --scope --collect --quiet --expand-environment=no --";
        assert_eq!(calls.lines().count(), 6, "{calls}");
        assert!(calls.lines().all(|l| l.starts_with(options)), "{calls}");
        assert_eq!(calls.lines().next(), Some(&*format!("{options} true")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn pairs(list: &[(&str, &str)]) -> Vars {
        list.iter().map(|(k, v)| (k.into(), v.into())).collect()
    }

    /// What `systemd --user` has now stands over what the companion was started with; the display is taken whole.
    #[test]
    fn the_managers_environment_stands_over_the_kept_one() {
        let sorted = |kept: &[(&str, &str)], now: &[(&str, &str)]| {
            let mut vars = with_managers(pairs(kept), pairs(now));
            vars.sort();
            vars
        };
        // At log-in: started before the desktop gave its display.
        assert_eq!(
            sorted(
                &[("HOME", "/h"), ("INVOCATION_ID", "1"), ("PATH", "/bin")],
                &[("PATH", "/usr/bin"), ("WAYLAND_DISPLAY", "wayland-0")]
            ),
            pairs(&[
                ("HOME", "/h"),
                ("INVOCATION_ID", "1"),
                ("PATH", "/usr/bin"),
                ("WAYLAND_DISPLAY", "wayland-0")
            ])
        );
        // Another session: its display, and nothing of the one before.
        assert_eq!(
            sorted(
                &[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-0")],
                &[("DISPLAY", ":1"), ("WAYLAND_DISPLAY", "")]
            ),
            pairs(&[("DISPLAY", ":1")])
        );
        // The manager has no display: the kept one stays.
        assert_eq!(
            sorted(&[("DISPLAY", ":0")], &[("DISPLAY", ""), ("LANG", "C")]),
            pairs(&[("DISPLAY", ":0"), ("LANG", "C")])
        );
    }

    /// The manager is asked through `busctl`; a value comes as it is, an entry that is none is left out, and without
    /// an answer in time, or in its shape, there is nothing to put over the kept environment.
    #[test]
    fn the_managers_environment_is_read_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("devtabd-manager-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let asked = |name: &str, script: &str, patience| {
            let program = dir.join(name);
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            crate::sys::set_mode(&program, 0o755).unwrap();
            managers_environment(&program, &plain().vars, patience)
        };
        let answer = r#"{"type":"as","data":["DISPLAY=:0","A=b c 'd' $e \"f\"\ng=h","none","=x"]}"#;
        assert_eq!(
            asked(
                "answers",
                &format!(
                    "[ \"$1 $2 $3\" = '--user --json=short get-property' ] || exit 1\ncat <<'END'\n{answer}\nEND"
                ),
                PATIENCE
            ),
            Some(pairs(&[("DISPLAY", ":0"), ("A", "b c 'd' $e \"f\"\ng=h")]))
        );
        assert_eq!(
            asked("fails", "echo '{\"data\":[\"A=b\"]}'; exit 1", PATIENCE),
            None
        );
        assert_eq!(asked("other", "echo 'DISPLAY=:0'", PATIENCE), None);
        let silent = format!("while [ -e '{}' ]; do sleep 0.05; done", dir.display());
        assert_eq!(asked("silent", &silent, std::time::Duration::ZERO), None);
        assert_eq!(
            managers_environment(&dir.join("no-such-program"), &plain().vars, PATIENCE),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without the option of systemd 254 the scope is made without it; where none can be made there is none, and the
    /// program is started directly.
    #[test]
    fn a_scope_is_tried_before_it_is_used() {
        let dir = std::env::temp_dir().join(format!("devtabd-scope-try-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tried = |name: &str, refused: &str| {
            let (runner, log) = scope_runner(&dir, name, refused);
            let options = Scope::tried(&runner, &plain().vars, PATIENCE).map(|s| s.options);
            let calls = std::fs::read_to_string(log).unwrap().lines().count();
            (options, calls)
        };
        assert_eq!(tried("new", "none refused"), (Some(SCOPE_OPTIONS), 1));
        assert_eq!(
            tried("before-254", "--expand-environment=no"),
            (Some(SCOPE_OPTIONS_BEFORE_254), 2)
        );
        assert_eq!(tried("no-systemd", "--user"), (None, 2));
        assert!(Scope::tried(&dir.join("no-such-program"), &plain().vars, PATIENCE).is_none());
        // One that does not answer (it waits until the test's folder is gone).
        let hangs = dir.join("hangs");
        std::fs::write(
            &hangs,
            format!(
                "#!/bin/sh\nwhile [ -e '{}' ]; do sleep 0.05; done\n",
                hangs.display()
            ),
        )
        .unwrap();
        crate::sys::set_mode(&hangs, 0o755).unwrap();
        assert!(Scope::tried(&hangs, &plain().vars, std::time::Duration::ZERO).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_cgroup_of_the_companion_s_unit_is_the_service_manager_s() {
        let unit = "dev.devtab.companion.service";
        let user = "/user.slice/user-1000.slice/user@1000.service";
        // Started by its unit (the unified hierarchy; systemd's own of cgroup v1, beside the controllers').
        assert!(in_unit_cgroup(
            &format!("0::{user}/app.slice/{unit}\n"),
            unit
        ));
        assert!(in_unit_cgroup(
            &format!(
                "12:cpu,cpuacct:/user.slice\n1:name=systemd:{user}/{unit}\n0::{user}/{unit}\n"
            ),
            unit
        ));
        // From a terminal: its scope, also once the shell is gone; a terminal that is a unit itself; a unit of
        // another name, or one whose name only ends like the companion's.
        for path in [
            format!("{user}/app.slice/app-org.gnome.Terminal.slice/vte-spawn-0f3c.scope"),
            format!("{user}/app.slice/app-ghostty-surface-transient-6590.scope/init.scope"),
            format!("{user}/app.slice/app-org.gnome.Terminal.slice/gnome-terminal-server.service"),
            format!("{user}/app.slice/run-u12.service"),
            format!("{user}/app.slice/x{unit}"),
            format!("{user}/app.slice/{unit}/child"),
            "/".to_owned(),
        ] {
            assert!(!in_unit_cgroup(&format!("0::{path}\n"), unit), "{path}");
        }
        assert!(!in_unit_cgroup("", unit));
        assert!(!in_unit_cgroup(unit, unit));
    }

    #[test]
    fn browsers_are_found_only_under_the_roots_given() {
        use devtab_companion_api::admin::BrowserKind;
        let home = Path::new("/h/someone");
        assert_eq!(
            home.join(browsers::data_in_home(BrowserKind::Chrome)),
            Path::new("/h/someone/.config/google-chrome")
        );
        assert_eq!(
            browsers::data_in_home(BrowserKind::Firefox),
            ".mozilla/firefox"
        );
        for kind in BrowserKind::CHROMIUM
            .into_iter()
            .chain([BrowserKind::Firefox])
        {
            assert!(
                kind == BrowserKind::Firefox
                    || browsers::data_in_home(kind).starts_with(".config/")
            );
            assert!(
                !browsers::executable_in_apps(kind).contains('/'),
                "{kind:?}"
            );
            assert!(devtab_companion_api::open::valid_bundle_id(
                browsers::bundle_id(kind)
            ));
        }
    }

    #[test]
    fn the_companion_s_own_link_registration_is_known_by_its_desktop_file_id() {
        use crate::sys::Registrar as _;
        use integration::{DesktopDatabase, LINK_ID, LINK_ITEM, OPEN_WITH_ITEM};
        let applications = Path::new("/h/someone/.local/share/applications");
        let item = applications.join(LINK_ITEM);
        // What `xdg-mime query default x-scheme-handler/devtab` prints for the entry `on url` placed.
        assert!(DesktopDatabase.is_own_handler("dev.devtab.link-devtab.desktop", &item, LINK_ID));
        // Another application, the entry of "Open With", the identifier the entry declares, another case: not ours
        // (desktop file ids are compared as they are written).
        for other in [
            "org.other.Browser.desktop",
            &format!("{OPEN_WITH_ITEM}-devtab.desktop"),
            LINK_ID,
            "Dev.Devtab.Link-devtab.desktop",
            "",
        ] {
            assert!(
                !DesktopDatabase.is_own_handler(other, &item, LINK_ID),
                "{other}"
            );
        }
    }

    #[test]
    fn an_item_s_identifier_is_read_from_its_desktop_entry_never_through_a_symlink() {
        let dir = std::env::temp_dir().join(format!("devtabd-item-{}", std::process::id()));
        let item = dir.join(integration::OPEN_WITH_ITEM);
        std::fs::create_dir_all(&item).unwrap();
        std::fs::write(
            item.join(integration::ENTRY_IN_ITEM),
            "[Desktop Entry]\nType=Application\nExec=devtab-open --file -- %f\nIcon=icon.png\nX-DevTab-Id=dev.devtab.open\n",
        )
        .unwrap();
        assert_eq!(
            integration::item_id(&item).as_deref(),
            Some(integration::OPEN_WITH_ID)
        );
        std::os::unix::fs::symlink(&item, dir.join("link")).unwrap();
        assert_eq!(integration::item_id(&dir.join("link")), None);
        assert_eq!(integration::item_id(&dir.join("missing")), None);
        assert!(integration::helper_in(&item).ends_with("dev.devtab.open/devtab-open"));
        integration::finish_placed(&item, &item).unwrap();
        let entry = std::fs::read_to_string(item.join(integration::ENTRY_IN_ITEM)).unwrap();
        assert!(entry.contains(&format!(
            "Exec={} --file -- %f\n",
            integration::helper_in(&item).display()
        )));
        assert!(entry.contains("X-DevTab-Id=dev.devtab.open\n"));
        assert!(entry.contains(&format!("Icon={}\n", item.join("icon.png").display())));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // One test for the whole mailbox: it belongs to the process, and tests run on threads of one process.
    #[test]
    fn notify_waits_for_a_taker_which_takes_each_message_once() {
        let _ = take_notifications();
        mailbox().asked = None;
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
        assert!(notify("DevTab.Dev", "a second message"));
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
        assert_eq!(cred.token.pid, cred.pid);
        assert!(cred.token.start_time.is_some());
        let exe = process_path(cred.pid).unwrap();
        assert_eq!(
            exe.canonicalize().unwrap(),
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
    }

    #[test]
    fn this_process_is_not_sandboxed_and_another_start_time_cannot_tell() {
        let (a, _b) = UnixStream::pair().unwrap();
        let cred = peer_cred(&a).unwrap();
        assert!(sandbox_detection_available());
        // The tests may run inside a sandbox of their own (a CI container): then the answer is "sandboxed", never
        // an error; outside one it is "not sandboxed", because the peer is this very process.
        assert!(sandboxed(cred.token).is_some());
        let stale = AuditToken {
            start_time: cred.token.start_time.map(|t| t + 1),
            ..cred.token
        };
        assert_eq!(sandboxed(stale), None);
        assert_eq!(
            sandboxed(AuditToken {
                pid: cred.pid,
                start_time: None
            }),
            None
        );
    }

    #[test]
    fn the_sandbox_decision_from_facts_against_the_supervisor_s_own() {
        let free = SandboxFacts {
            other_namespaces: Some(vec![]),
            seccomp: Some(0),
            pid_depth: Some(1),
            apparmor: Some("unconfined".into()),
            flatpak: Some(false),
            snap: Some(false),
        };
        let own = SandboxFacts {
            other_namespaces: Some(vec![]),
            ..free.clone()
        };
        assert_eq!(free.decide(&own), Some(false));
        // Ubuntu gives many applications a profile in unconfined mode: not a sandbox.
        let profiled = SandboxFacts {
            apparmor: Some("chrome (unconfined)".into()),
            ..free.clone()
        };
        assert_eq!(profiled.decide(&own), Some(false));
        for marked in [
            SandboxFacts {
                other_namespaces: Some(vec!["mnt"]),
                ..free.clone()
            },
            SandboxFacts {
                seccomp: Some(2),
                ..free.clone()
            },
            SandboxFacts {
                pid_depth: Some(2),
                ..free.clone()
            },
            SandboxFacts {
                apparmor: Some("snap.code.code (enforce)".into()),
                ..free.clone()
            },
            SandboxFacts {
                flatpak: Some(true),
                ..free.clone()
            },
            SandboxFacts {
                snap: Some(true),
                ..free.clone()
            },
        ] {
            assert_eq!(marked.decide(&own), Some(true), "{marked:?}");
        }
        // The supervisor itself under a seccomp filter, in a nested pid namespace, in the same Flatpak: a peer with
        // the same marks is not told apart by them.
        let filtered_own = SandboxFacts {
            seccomp: Some(2),
            pid_depth: Some(2),
            flatpak: Some(true),
            apparmor: Some("ci (enforce)".into()),
            ..own.clone()
        };
        let same_as_own = SandboxFacts {
            other_namespaces: Some(vec![]),
            ..filtered_own.clone()
        };
        assert_eq!(same_as_own.decide(&filtered_own), Some(false));
        // Namespaces unreadable and nothing else marked: cannot tell.
        let hidden = SandboxFacts {
            other_namespaces: None,
            ..free.clone()
        };
        assert_eq!(hidden.decide(&own), None);
        // Unreadable namespaces do not hide a mark that is readable.
        let hidden_but_filtered = SandboxFacts {
            other_namespaces: None,
            seccomp: Some(2),
            ..free
        };
        assert_eq!(hidden_but_filtered.decide(&own), Some(true));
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
        assert!(has_controlling_tty(-5).is_none());
        assert!(user_shell().is_none_or(|s| s.is_absolute()));
        assert!(thread_count().is_some_and(|n| n >= 1));
    }

    #[test]
    fn volume_queries_answer_for_the_temporary_directory() {
        assert!(is_local_volume(&std::env::temp_dir()).is_ok());
        assert!(case_sensitive(&std::env::temp_dir()).is_some());
        assert!(is_local_volume(Path::new("/nonexistent/devtab")).is_err());
    }

    /// The process's own environment and no scope.
    fn plain() -> Surroundings {
        Surroundings {
            vars: crate::env::inherited::vars(),
            scope: None,
        }
    }

    /// A stand-in that writes its arguments, one a line, to `out` (into a temporary file renamed into place), and
    /// the lines it wrote once it ran.
    fn stand_in(dir: &Path, name: &str) -> (PathBuf, PathBuf) {
        let (program, out) = (dir.join(name), dir.join(format!("{name}.out")));
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{out}.tmp'\nmv '{out}.tmp' '{out}'\n",
                out = out.display()
            ),
        )
        .unwrap();
        crate::sys::set_mode(&program, 0o755).unwrap();
        (program, out)
    }

    fn given(out: &Path) -> Vec<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        loop {
            if let Ok(text) = std::fs::read_to_string(out) {
                return text.lines().map(str::to_owned).collect();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the stand-in did not run"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// The file manager, the browser and the default program get what `xdg-open` would: one argument (a file's
    /// folder to show it), no shell — a name with `;` and `$(…)` reaches the program as it is. A stand-in records
    /// it; nothing is opened.
    #[test]
    fn reveal_file_and_folder() {
        let dir = std::env::temp_dir().join(format!("devtabd-reveal-{}", std::process::id()));
        let folder = dir.join("a folder");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("b; $(touch x).txt");
        std::fs::write(&file, "").unwrap();
        let cases: [(&str, &std::ffi::OsStr, &Path); 4] = [
            ("file", reveal_argument(&file, false).as_os_str(), &folder),
            (
                "folder",
                reveal_argument(&folder, true).as_os_str(),
                &folder,
            ),
            ("open", file.as_os_str(), &file),
            (
                "address",
                "https://example.com/a?b=1".as_ref(),
                Path::new("https://example.com/a?b=1"),
            ),
        ];
        for (name, argument, expected) in cases {
            let (program, out) = stand_in(&dir, name);
            assert_eq!(
                run_opener(&plain(), &program, argument, PATIENCE),
                Ok(()),
                "{name}"
            );
            assert_eq!(given(&out), [expected.to_string_lossy()], "{name}");
        }
        // A program that cannot be started: failed.
        assert_eq!(
            run_opener(
                &plain(),
                &dir.join("no-such-program"),
                file.as_os_str(),
                PATIENCE
            ),
            Err(crate::sys::Unavailable::Failed)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in `xdg-open` that exits with `code`.
    fn exiting(dir: &Path, code: i32) -> PathBuf {
        let program = dir.join(format!("exit-{code}"));
        std::fs::write(&program, format!("#!/bin/sh\nexit {code}\n")).unwrap();
        crate::sys::set_mode(&program, 0o755).unwrap();
        program
    }

    /// `xdg-open` is waited for: its exit 3 ("no method available for opening") is a type without a program, any
    /// other failure is failed, 0 is started; one still running after the patience counts as started.
    #[test]
    fn xdg_open_exit_codes() {
        use crate::sys::Unavailable::{Failed, NoAssociation};
        let dir = std::env::temp_dir().join(format!("devtabd-xdg-exit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::ffi::OsStr::new("/a/b.unknown-type");
        for (code, outcome) in [
            (0, Ok(())),
            (XDG_OPEN_IMPOSSIBLE, Err(NoAssociation)),
            (1, Err(Failed)),
            (2, Err(Failed)),
            (4, Err(Failed)),
            (5, Err(Failed)),
        ] {
            assert_eq!(
                run_opener(&plain(), &exiting(&dir, code), file, PATIENCE),
                outcome,
                "{code}"
            );
        }
        assert_eq!(opener_outcome(None), Err(Failed), "ended by a signal");
        // A program still running when the patience is over (none here): started. It waits for a file the test
        // makes afterwards (or for its own folder to go), then exits with a failure nobody waits for any more.
        let flag = dir.join("go");
        let waits = dir.join("waits");
        std::fs::write(
            &waits,
            format!(
                "#!/bin/sh\nwhile [ ! -e '{flag}' ] && [ -e '{me}' ]; do sleep 0.05; done\nexit 4\n",
                flag = flag.display(),
                me = waits.display()
            ),
        )
        .unwrap();
        crate::sys::set_mode(&waits, 0o755).unwrap();
        assert_eq!(
            run_opener(&plain(), &waits, file, std::time::Duration::ZERO),
            Ok(())
        );
        std::fs::write(&flag, "").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without `xdg-open` in the folders looked in, or without a graphical session, there is nothing to open with
    /// (`no-file-manager` for a reveal, `no-opener` for an address or a file); a stand-in is taken first.
    #[test]
    fn without_xdg_open_or_a_display_nothing_opens() {
        use crate::sys::Unavailable::NoOpener;
        let dir = std::env::temp_dir().join(format!("devtabd-xdg-{}", std::process::id()));
        let (empty, with) = (dir.join("empty"), dir.join("with"));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&with).unwrap();
        std::fs::write(with.join("xdg-open"), "").unwrap();
        let display = [("DISPLAY".into(), ":0".into())];
        let wayland = [("WAYLAND_DISPLAY".into(), "wayland-0".into())];
        assert_eq!(
            pick_opener(None, &display, std::slice::from_ref(&empty)),
            Err(NoOpener)
        );
        assert_eq!(pick_opener(None, &display, &[]), Err(NoOpener));
        assert_eq!(
            pick_opener(None, &[], std::slice::from_ref(&with)),
            Err(NoOpener)
        );
        assert_eq!(
            pick_opener(None, &wayland, &[empty.clone(), with.clone()]),
            Ok(with.join("xdg-open"))
        );
        let stand_in = dir.join("stand-in");
        assert_eq!(pick_opener(Some(stand_in.clone()), &[], &[]), Ok(stand_in));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
