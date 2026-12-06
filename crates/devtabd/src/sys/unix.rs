//! What is the same on every unix (macOS today): the parts of the system boundary that the standard library's unix
//! extensions answer, with no `unsafe` code. The other system's file (`windows.rs`) answers the same names its own
//! way; the rest of the supervisor uses only the names `sys/mod.rs` exports.

use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{FileTypeExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;
use std::process::{Child, Command};

pub use devtab_companion_api::platform::net::{UnixListener, UnixStream};

/// What separates the folders of `PATH`.
pub const PATH_SEPARATOR: &str = ":";

/// What the supervisor reads from a file's metadata the same way on every system: `mtime`, `mtime_nsec`, `size`
/// (on unix the standard library's own trait).
pub use std::os::unix::fs::MetadataExt;

/// The variables that name the temporary folder, in order, and the folder when none is set.
pub const TEMP_VARIABLES: &[&str] = &["TMPDIR"];
pub const DEFAULT_TEMP: &str = "/tmp";

/// Binds a listening socket at `name` (a file name in the current folder: `sun_path` is short) and makes it 0600.
pub fn bind_socket(name: &str) -> io::Result<UnixListener> {
    let listener = UnixListener::bind(name)?;
    std::fs::set_permissions(name, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Ends a connection refused before what the peer sent was read, after its last answer: nothing to do here (a unix
/// socket closed with unread data still lets the peer read what was written to it).
pub fn end_refused(_stream: &mut UnixStream) {}

/// Whether the entry `meta` (from `symlink_metadata` of `path`) is a socket.
pub fn is_socket(meta: &Metadata, _path: &Path) -> bool {
    meta.file_type().is_socket()
}

/// Starts the child of `command` (set up by [`super::new_process_group`] or [`super::new_session`] first, when it
/// needs a group of its own): the group is made at fork, so this only spawns.
pub fn spawn(command: &mut Command) -> io::Result<Child> {
    command.spawn()
}

/// A file's identity: its volume and its number there (`st_dev`, `st_ino`), from `meta` (the path is not looked at
/// again).
pub fn file_id(_path: &Path, meta: &Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

/// The identity of an open file (`fstat`): what [`file_id`] says of the path it was opened at, if nothing replaced
/// it meanwhile.
pub fn file_id_of(file: &File) -> io::Result<(u64, u64)> {
    file.metadata().map(|m| (m.dev(), m.ino()))
}

/// When a file was last modified: seconds since 1970 and nanoseconds within that second (`st_mtime`,
/// `st_mtime_nsec`).
pub fn mtime_parts(meta: &Metadata) -> (i64, i64) {
    (meta.mtime(), meta.mtime_nsec())
}

/// The user id of the owner of the entry `meta` (of `path`).
pub fn owner_uid(_path: &Path, meta: &Metadata) -> u32 {
    meta.uid()
}

/// Whether the person may write the file: their own, with the owner's write permission.
pub fn writable_by_me(_path: &Path, meta: &Metadata) -> bool {
    meta.uid() == super::uid() && meta.mode() & 0o200 != 0
}

/// Gives `file` the permission bits of `meta` (a file that replaces another keeps its permissions).
pub fn keep_permissions(file: &File, meta: &Metadata) -> io::Result<()> {
    file.set_permissions(std::fs::Permissions::from_mode(meta.mode() & 0o7777))
}

/// Gives the file at `path` the permission bits `mode`.
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

/// The permission bits of a file (`mode & 0o7777`).
pub fn mode_of(meta: &Metadata) -> u32 {
    meta.mode() & 0o7777
}

/// Whether `meta` (followed, of `path`) is a regular file someone may execute.
pub fn is_executable(_path: &Path, meta: &Metadata) -> bool {
    meta.is_file() && meta.permissions().mode() & 0o111 != 0
}

/// Whether git runs the file `meta` (of `path`) as a hook: a regular file someone may execute.
pub fn runs_as_hook(path: &Path, meta: &Metadata) -> bool {
    is_executable(path, meta)
}

/// The name of a program's executable file: on unix the name itself.
pub fn executable_name(name: &str) -> std::borrow::Cow<'_, str> {
    std::borrow::Cow::Borrowed(name)
}

/// Makes `dir` (a folder that exists, not a symlink) private: 0700.
pub fn make_private_dir(dir: &Path, meta: &Metadata) -> io::Result<()> {
    if meta.permissions().mode() & 0o777 != 0o700 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Makes the file at `path` private: 0600.
pub fn make_private_file(path: &Path, meta: &Metadata) -> io::Result<()> {
    if meta.permissions().mode() & 0o777 != 0o600 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// The permission bits `devtab doctor` shows for `path` (`mode & 0o777`).
pub fn privacy_mode(_path: &Path, meta: &Metadata) -> u32 {
    meta.permissions().mode() & 0o777
}

/// Opens a file with `options`, creating it 0600 when it is created.
pub fn open_private(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    options.mode(0o600).open(path)
}

/// Creates a folder with the permission bits `mode` (the umask still applies).
pub fn create_dir_with_mode(dir: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new().mode(mode).create(dir)
}

/// Makes a symlink at `link` to the file `target` (tests and fixtures).
pub fn symlink_file(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Makes a symlink at `link` to the folder `target` (tests and fixtures).
pub fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Random bytes from the system (`/dev/urandom`); `None` when it cannot be read.
pub fn random_bytes(out: &mut [u8]) -> Option<()> {
    use std::io::Read as _;
    File::open("/dev/urandom").ok()?.read_exact(out).ok()
}

/// Milliseconds the machine has been awake since the process first asked: the standard library's monotonic clock,
/// which stands still while the machine sleeps (`CLOCK_MONOTONIC` on Linux, `CLOCK_UPTIME_RAW` on macOS).
pub fn awake_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let start = START.get_or_init(std::time::Instant::now);
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A stop the person asked for: launchd and systemd do not start a clean exit again, so there is nothing to note
/// (on Windows the Task Scheduler's repetition would start it again).
pub fn note_stopped(_marker: &Path) {}

/// Never: launchd and systemd do not start the supervisor again after a clean exit.
pub fn stays_stopped(_marker: &Path) -> bool {
    false
}
