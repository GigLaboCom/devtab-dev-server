//! The Windows implementation of the system boundary (`sys/mod.rs` names the interface), with `macos.rs` the only
//! modules of the supervisor with `unsafe` code: thin calls into the Windows API (`windows-sys`) that the standard
//! library does not offer. Each function checks its arguments and the call's result; nothing here keeps raw
//! pointers past the call. Supported: Windows 10 22H2 and Windows 11, x64.
//!
//! - the three sockets are unix sockets (`AF_UNIX`, Windows 10 1803 and later) in the state folder, like on the
//!   other systems: the same half-close, timeouts and paths, so the protocols and their tests are the same. The
//!   listening socket is made without the inherit flag (`WSA_FLAG_NO_HANDLE_INHERIT`);
//! - who is on the other end: its process id (`SIO_AF_UNIX_GETPEERPID`), then the process's token
//!   (`OpenProcessToken`): its user (`TokenUser`, compared with this process's), its integrity level
//!   (`TokenIntegrityLevel`) and whether it runs in an app container (`TokenIsAppContainer`) — below the medium
//!   level or in a container counts as sandboxed; its executable (`QueryFullProcessImageNameW`);
//! - another process's current folder and whether it has a console: read from its process parameters
//!   (`NtQueryInformationProcess` for the address of its environment block, `ReadProcessMemory`), the way process
//!   tools read them — the layout is not documented but has not changed since Windows XP x64;
//! - the children it starts (git, the hooks git runs, a login shell) each go into a job object of their own
//!   (`CreateJobObjectW`, `AssignProcessToJobObject` while the child is suspended), with kill-on-close: stopping
//!   ends the whole job (`TerminateJobObject`), and nothing of it outlives the supervisor;
//! - whether a terminal session's shell runs a program: it has a child process (a snapshot of the system's processes,
//!   `CreateToolhelp32Snapshot`, each child started after the shell: `GetProcessTimes`);
//! - whether a volume is local (`GetDriveTypeW` of its root), case-sensitive (the folder's own flag,
//!   `FileCaseSensitiveInfo`), its free space (`GetDiskFreeSpaceExW`); a file's identity (the volume's serial number
//!   and the file's index, `GetFileInformationByHandle`);
//! - files only this user may open: a protected access list of this user and the system (`SetNamedSecurityInfoW`)
//!   on the state folder, which everything created inside inherits — Windows's 0700 and 0600;
//! - handles: the ones this process inherited lose their inherit flag at start (the sweep of `devtab-fds`);
//! - "Open With" and links: the person's classes in the registry (`HKCU\Software\Classes`), then
//!   `SHChangeNotify(SHCNE_ASSOCCHANGED)` (`integration`).
//! - its own output: `devtabd` is a program of the Windows subsystem, so the Task Scheduler starts it without a
//!   console window; from a terminal it attaches to the terminal's console (`AttachConsole`), under the Task
//!   Scheduler its stderr goes to a file (`SetStdHandle`). Every child it starts gets `CREATE_NO_WINDOW`, else each
//!   program of the console subsystem among them would open a console window of its own.

#![allow(unsafe_code)]

pub mod foreground;
mod recycle;
mod registry;

use devtab_companion_api::layout::{stop_mark, stop_mark_names};
use std::ffi::{OsStr, OsString, c_void};
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::windows::io::{
    AsRawHandle as _, AsRawSocket as _, FromRawHandle as _, FromRawSocket as _, IntoRawHandle as _,
    OwnedHandle,
};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_SUCCESS, FILETIME, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Networking::WinSock::{
    AF_UNIX, INVALID_SOCKET, SIO_AF_UNIX_GETPEERPID, SOCK_STREAM, SOCKADDR, SOCKADDR_UN,
    SOCKET_ERROR, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSADATA, WSAIoctl, WSASocketW,
    WSAStartup, bind, closesocket, listen,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, ACL_REVISION, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSidSubAuthority,
    GetSidSubAuthorityCount, GetTokenInformation, InitializeAcl,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TOKEN_STATISTICS, TOKEN_USER, TokenIntegrityLevel, TokenIsAppContainer, TokenStatistics,
    TokenUser, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_TAG_INFO, FILE_CASE_SENSITIVE_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileAttributeTagInfo, FileCaseSensitiveInfo, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetFileInformationByHandle, GetFileInformationByHandleEx, GetVolumePathNameW,
    QueryDosDeviceW,
};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::SystemServices::{
    FILE_CS_FLAG_CASE_SENSITIVE_DIR, IO_REPARSE_TAG_AF_UNIX, SECURITY_MANDATORY_MEDIUM_RID,
};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, IsWow64Process2, OpenProcess,
    OpenProcessToken, PROCESS_BASIC_INFORMATION, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW, ResumeThread,
};
use windows_sys::Win32::System::WindowsProgramming::{
    DRIVE_NO_ROOT_DIR, DRIVE_REMOTE, DRIVE_UNKNOWN,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub use devtab_companion_api::platform::net::{UnixListener, UnixStream};

/// The most a refused connection's peer may still send before it is closed (more than one request may hold).
const MOST_DROPPED: usize = 1 << 20;

/// Ends a connection refused before what the peer sent was read, after its last answer: Windows resets a socket
/// closed with unread data, and the reset drops what the peer had not read yet — the answer. So the writing side is
/// shut (the peer reads the answer, then the end), and what the peer sent is read and dropped until it closes its
/// side: at most [`MOST_DROPPED`] bytes, a wait of at most five seconds for each read.
pub fn end_refused(stream: &mut UnixStream) {
    use std::io::Read as _;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut dropped = [0u8; 4096];
    let mut left = MOST_DROPPED;
    while left > 0 {
        match stream.read(&mut dropped) {
            Ok(0) | Err(_) => break,
            Ok(n) => left = left.saturating_sub(n),
        }
    }
}

/// What separates the folders of `PATH`.
pub const PATH_SEPARATOR: &str = ";";

/// What the supervisor reads from a file's metadata the same way on every system, as the unix trait names it:
/// `mtime` and `mtime_nsec` (from the last write time), `size` (the length).
pub trait MetadataExt {
    fn mtime(&self) -> i64;
    fn mtime_nsec(&self) -> i64;
    /// The time of the last change of the entry: the standard library's metadata of Windows carries no change time
    /// (`FILE_BASIC_INFO.ChangeTime` needs the file's handle), so the last write time stands for it.
    fn ctime(&self) -> i64;
    fn ctime_nsec(&self) -> i64;
    fn size(&self) -> u64;
}

impl MetadataExt for Metadata {
    fn mtime(&self) -> i64 {
        mtime_parts(self).0
    }
    fn mtime_nsec(&self) -> i64 {
        mtime_parts(self).1
    }
    fn ctime(&self) -> i64 {
        mtime_parts(self).0
    }
    fn ctime_nsec(&self) -> i64 {
        mtime_parts(self).1
    }
    fn size(&self) -> u64 {
        self.len()
    }
}

/// The variables that name the temporary folder, in order, and the folder when none is set.
pub const TEMP_VARIABLES: &[&str] = &["TMPDIR", "TEMP", "TMP"];
pub const DEFAULT_TEMP: &str = r"C:\Windows\Temp";

/// `path` as a NUL-terminated wide string.
fn wide(path: &OsStr) -> Vec<u16> {
    path.encode_wide().chain(std::iter::once(0)).collect()
}

/// A handle owned here, closed when dropped; `None` for a null or invalid one.
fn owned(handle: HANDLE) -> Option<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        None
    } else {
        // SAFETY: a handle just returned to this process by a successful call, owned by nothing else.
        Some(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

/// Memory the system allocated with `LocalAlloc`, freed when dropped.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from a call that allocates with `LocalAlloc`; freed once.
            unsafe { LocalFree(self.0 as HLOCAL) };
        }
    }
}

/// The text of a NUL-terminated wide string the system returned.
fn from_wide_ptr(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: `ptr` points to a NUL-terminated wide string the system just returned, alive here.
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` wide characters before the NUL are readable.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) })
}

// ---------------------------------------------------------------------------------------------------------------
// Tokens and the peer.

/// One piece of a token's information, in a buffer of the size the system asks for.
/// The buffer is of `u64`s: aligned for the structures the call writes (`TOKEN_USER`, `TOKEN_MANDATORY_LABEL`).
fn token_info(token: HANDLE, class: i32) -> Option<Vec<u64>> {
    let mut size = 0u32;
    // SAFETY: a size query with no buffer; the call writes the size needed.
    unsafe { GetTokenInformation(token, class, std::ptr::null_mut(), 0, &raw mut size) };
    if size == 0 || size > 64 * 1024 {
        return None;
    }
    let mut buf = vec![0u64; usize::try_from(size).ok()?.div_ceil(8)];
    // SAFETY: `buf` is writable for at least `size` bytes.
    let ok =
        unsafe { GetTokenInformation(token, class, buf.as_mut_ptr().cast(), size, &raw mut size) };
    (ok != 0).then_some(buf)
}

/// The facts of a token the supervisor needs: its user's SID (as text), its integrity level and whether it runs in
/// an app container.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TokenFacts {
    user: String,
    integrity: u32,
    app_container: bool,
}

fn token_facts(token: HANDLE) -> Option<TokenFacts> {
    let user = token_info(token, TokenUser)?;
    // SAFETY: the buffer holds a `TOKEN_USER` the call wrote (its size was checked by the call), and its `u64`s
    // align it.
    let sid = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` points into `user`, alive here; `text` receives a `LocalAlloc`ed string.
    if unsafe { ConvertSidToStringSidW(sid, &raw mut text) } == 0 {
        return None;
    }
    let text = Local(text.cast());
    let user = from_wide_ptr(text.0.cast());
    let label = token_info(token, TokenIntegrityLevel)?;
    // SAFETY: the buffer holds a `TOKEN_MANDATORY_LABEL`, aligned by its `u64`s; its SID points into the same buffer.
    let integrity = unsafe {
        let label_sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let count = *GetSidSubAuthorityCount(label_sid);
        if count == 0 {
            return None;
        }
        *GetSidSubAuthority(label_sid, u32::from(count) - 1)
    };
    let container = token_info(token, TokenIsAppContainer)?;
    let app_container = container.first().is_some_and(|&w| w != 0);
    Some(TokenFacts {
        user,
        integrity,
        app_container,
    })
}

/// The facts of a process's token.
fn process_token_facts(process: HANDLE) -> Option<TokenFacts> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: a process handle with query rights and a writable handle.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return None;
    }
    let token = owned(token)?;
    token_facts(token.as_raw_handle())
}

/// This process's own token facts, read once.
fn my_facts() -> Option<&'static TokenFacts> {
    static MINE: OnceLock<Option<TokenFacts>> = OnceLock::new();
    // SAFETY: the pseudo handle of this process.
    MINE.get_or_init(|| process_token_facts(unsafe { GetCurrentProcess() }))
        .as_ref()
}

/// What the token of the process on the other end of a socket says, read when the connection was accepted.
/// Windows has no audit token: these are the token's own facts. The default is "not known" (sandboxing cannot be
/// told).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuditToken {
    /// Whether the facts were read.
    pub known: bool,
    /// The relative id of the integrity level (`SECURITY_MANDATORY_*_RID`: 0x2000 medium, 0x3000 high).
    pub integrity: u32,
    /// Whether the process runs in an app container.
    pub app_container: bool,
}

/// What the system says about the other end of a socket. Windows has no numeric user id: `uid` is 0 when the
/// peer's user is this process's user (their SIDs are equal), and `u32::MAX` otherwise, so that [`uid`] (0) is
/// compared as on the other systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCred {
    pub uid: u32,
    pub pid: i32,
    pub token: AuditToken,
}

/// Opens a process of this session with the rights given.
fn open_process(pid: u32, rights: u32) -> Option<OwnedHandle> {
    // SAFETY: plain call; the handle is checked and owned.
    owned(unsafe { OpenProcess(rights, 0, pid) })
}

/// The peer's process id, user and token facts.
pub fn peer_cred(stream: &UnixStream) -> io::Result<PeerCred> {
    let mut pid = 0u32;
    let mut returned = 0u32;
    // SAFETY: an open socket; the output buffer is one writable `u32` of the size given; no overlapped I/O.
    let rc = unsafe {
        WSAIoctl(
            usize::try_from(stream.as_raw_socket()).unwrap_or(INVALID_SOCKET),
            SIO_AF_UNIX_GETPEERPID,
            std::ptr::null(),
            0,
            (&raw mut pid).cast(),
            4,
            &raw mut returned,
            std::ptr::null_mut(),
            None,
        )
    };
    // The call answers the four bytes of the process id but reports 0 bytes returned (seen on Windows 10 22H2).
    if rc == SOCKET_ERROR || returned > 4 || pid == 0 {
        return Err(io::Error::other(
            "the socket does not tell its peer's process",
        ));
    }
    let process = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION)
        .ok_or_else(io::Error::last_os_error)?;
    let facts = process_token_facts(process.as_raw_handle())
        .ok_or_else(|| io::Error::other("the peer's token cannot be read"))?;
    let mine = my_facts().ok_or_else(|| io::Error::other("this process's token cannot be read"))?;
    Ok(PeerCred {
        uid: if facts.user == mine.user { 0 } else { u32::MAX },
        pid: i32::try_from(pid).map_err(|_| io::Error::other("process id out of range"))?,
        token: AuditToken {
            known: true,
            integrity: facts.integrity,
            app_container: facts.app_container,
        },
    })
}

/// Whether the process behind `token` is sandboxed: in an app container, or below the medium integrity level (a
/// low-integrity process, as browsers' and readers' sandboxes run). `None` when its token was not read.
pub fn sandboxed(token: AuditToken) -> Option<bool> {
    token
        .known
        .then_some(token.app_container || token.integrity < SECURITY_MANDATORY_MEDIUM_RID as u32)
}

/// Whether sandbox detection is available: the token of every process says it.
pub fn sandbox_detection_available() -> bool {
    true
}

/// The real user id of this process: Windows has none, see [`PeerCred`].
pub fn uid() -> u32 {
    0
}

/// The executable of a running process.
pub fn process_path(pid: i32) -> Option<PathBuf> {
    let process = open_process(u32::try_from(pid).ok()?, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = vec![0u16; 32 * 1024];
    let mut size = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is writable for `size` wide characters; the call writes the length back.
    let ok = unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &raw mut size)
    };
    if ok == 0 || size == 0 {
        return None;
    }
    buf.truncate(size as usize);
    Some(PathBuf::from(OsString::from_wide(&buf)))
}

/// Reads `len` bytes at `address` of another process.
fn read_remote(process: HANDLE, address: usize, len: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; len];
    let mut read = 0usize;
    // SAFETY: `buf` is writable for `len` bytes; the system checks the remote range and reports what it read.
    let ok = unsafe {
        ReadProcessMemory(
            process,
            address as *const c_void,
            buf.as_mut_ptr().cast(),
            len,
            &raw mut read,
        )
    };
    (ok != 0 && read == len).then_some(buf)
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// What a 64-bit process's parameters hold: its current folder and its console handle. Offsets of the x64 layout
/// (`PEB.ProcessParameters` at 0x20; `RTL_USER_PROCESS_PARAMETERS.ConsoleHandle` at 0x10,
/// `CurrentDirectory.DosPath` at 0x38). A 32-bit process (WOW64) is not read.
fn process_parameters(pid: i32) -> Option<(PathBuf, u64)> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    let process = open_process(
        u32::try_from(pid).ok()?,
        PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
    )?;
    let handle = process.as_raw_handle();
    let mut machine = 0u16;
    let mut native = 0u16;
    // SAFETY: a process handle with query rights and two writable `u16`.
    if unsafe { IsWow64Process2(handle, &raw mut machine, &raw mut native) } == 0 || machine != 0 {
        return None;
    }
    // SAFETY: `PROCESS_BASIC_INFORMATION` is plain data; zeroed is a valid value the call overwrites.
    let mut info: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let size = u32::try_from(size_of::<PROCESS_BASIC_INFORMATION>()).ok()?;
    let mut returned = 0u32;
    // SAFETY: `info` is writable for `size` bytes.
    let status = unsafe {
        NtQueryInformationProcess(
            handle,
            ProcessBasicInformation,
            (&raw mut info).cast(),
            size,
            &raw mut returned,
        )
    };
    if status != 0 || info.PebBaseAddress.is_null() {
        return None;
    }
    let peb = read_remote(handle, info.PebBaseAddress as usize, 0x28)?;
    let params = usize::try_from(u64_at(&peb, 0x20)?).ok()?;
    let block = read_remote(handle, params, 0x48)?;
    let console = u64_at(&block, 0x10)?;
    let len = usize::from(u16::from_le_bytes(block.get(0x38..0x3A)?.try_into().ok()?));
    let buffer = usize::try_from(u64_at(&block, 0x40)?).ok()?;
    if len == 0 || len % 2 != 0 || len > 0x10000 {
        return None;
    }
    let raw = read_remote(handle, buffer, len)?;
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let mut cwd = OsString::from_wide(&units).into_string().ok()?;
    // `C:\work\` → `C:\work`; a drive's root keeps its separator.
    if cwd.len() > 3 && cwd.ends_with('\\') {
        cwd.pop();
    }
    Some((PathBuf::from(cwd), console))
}

/// The current folder of a running process of this user, from its process parameters (see the module's notes).
pub fn process_cwd(pid: i32) -> Option<PathBuf> {
    process_parameters(pid).map(|(cwd, _)| cwd)
}

/// Whether a running process of this user is attached to a console (Windows's terminal): its parameters name a
/// console handle. A process started without one (a window's program, `DETACHED_PROCESS`) has none.
pub fn has_controlling_tty(pid: i32) -> Option<bool> {
    // The console handle is a handle of that process, or a marker below 0 (detached, a new console).
    process_parameters(pid)
        .map(|(_, console)| console != 0 && i64::try_from(console).is_ok_and(|c| c > 0))
}

/// The system's own bash when it reads no `ENV` in an interactive shell: Windows has no bash of its own.
pub const SYSTEM_BASH_WITHOUT_ENV: Option<&str> = None;

/// The login shell of this user: Windows keeps none in its user database (the environment a sign-in gives lives in
/// the registry), so there is none to answer; a `SHELL` the supervisor inherited still names one.
pub fn user_shell() -> Option<PathBuf> {
    None
}

// ---------------------------------------------------------------------------------------------------------------
// Children: a job object each.

/// The job objects of the children started with [`spawn`], by the child's process id.
static JOBS: Mutex<Vec<(i32, OwnedHandle)>> = Mutex::new(Vec::new());

fn jobs() -> std::sync::MutexGuard<'static, Vec<(i32, OwnedHandle)>> {
    JOBS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How many processes of a job are still running; `None` when it cannot be asked.
fn active_processes(job: HANDLE) -> Option<u32> {
    // SAFETY: plain data; zeroed is a valid value the call overwrites.
    let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
    let size = u32::try_from(size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>()).ok()?;
    // SAFETY: a job handle and a writable structure of `size` bytes.
    let ok = unsafe {
        QueryInformationJobObject(
            job,
            JobObjectBasicAccountingInformation,
            (&raw mut info).cast(),
            size,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(info.ActiveProcesses)
}

/// Makes the child of `command` start in a group of its own. On Windows the group is a job object, which can hold
/// a process only once the process exists: [`spawn`] makes it. Nothing to set here; the child gets only the three
/// standard handles ([`pass_only_standard_descriptors`]).
pub fn new_process_group(command: &mut Command) {
    pass_only_standard_descriptors(command);
}

/// Makes the child of `command` start in a group of its own without a terminal: every child [`spawn`] starts has
/// no console window (`CREATE_NO_WINDOW`) and reads nothing a person types, so on Windows this is
/// [`new_process_group`].
pub fn new_session(command: &mut Command) {
    pass_only_standard_descriptors(command);
}

/// Starts the child of `command` in a job object of its own: created suspended, put into a new job (kill-on-close:
/// the job ends with the supervisor), then let run — so nothing it starts escapes the job. No console window opens.
pub fn spawn(command: &mut Command) -> io::Result<Child> {
    use std::os::windows::process::{ChildExt as _, CommandExt as _};
    command.creation_flags(CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    let mut child = command.spawn()?;
    let started = (|| -> io::Result<OwnedHandle> {
        // SAFETY: no attributes and no name: an unnamed job of this process.
        let job = owned(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) })
            .ok_or_else(io::Error::last_os_error)?;
        // SAFETY: plain data; zeroed is a valid value, then one flag is set.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).unwrap_or(0);
        // SAFETY: a job handle and a structure of `size` bytes.
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a job handle and the child's process handle, both open.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the child's main thread, suspended since it was created.
        let resumed = unsafe { ResumeThread(child.main_thread_handle().as_raw_handle()) };
        if resumed == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    })();
    match started {
        Ok(job) => {
            let pid = i32::try_from(child.id()).unwrap_or(0);
            let mut all = jobs();
            // Jobs whose processes all ended are closed; one that still runs something stays until it ends.
            all.retain(|(_, j)| active_processes(j.as_raw_handle()) != Some(0));
            all.push((pid, job));
            Ok(child)
        }
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

/// Ends every process of the job of a child the supervisor started. Windows has no gentle stop for a process
/// without a window (no SIGTERM): the job ends at once, as [`kill_group`] ends it — a lock file git was holding
/// (`index.lock`) can stay behind.
pub fn term_group(pgid: i32) {
    kill_group(pgid);
}

/// A hang-up of a group: Windows has none, the job ends as [`kill_group`] ends it (a terminal session's pseudo console
/// is closed by the session itself).
pub fn hangup_group(pgid: i32) {
    kill_group(pgid);
}

/// Ends every process of the job of a child the supervisor started.
pub fn kill_group(pgid: i32) {
    let all = jobs();
    if let Some((_, job)) = all.iter().find(|(pid, _)| *pid == pgid) {
        // SAFETY: an open job handle owned by the registry, which is locked.
        unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
    }
}

/// Whether any process of the child's job still runs.
pub fn group_alive(pgid: i32) -> bool {
    let all = jobs();
    all.iter()
        .find(|(pid, _)| *pid == pgid)
        .is_some_and(|(_, job)| active_processes(job.as_raw_handle()) != Some(0))
}

/// A child gets only the standard input, output and error. On Windows a child receives the handles marked
/// inheritable: the standard library makes every handle of its own without the flag and serialises the starting
/// of children, the sockets of the companion are made without it, and the ones the supervisor inherited lose it
/// at start ([`close_inherited_on_exec`]) — so there is nothing to do for one child. A handle another library makes
/// inheritable on purpose would still pass: none of the companion's does.
///
/// The child also gets no console window (`CREATE_NO_WINDOW`): the supervisor is a program of the Windows subsystem,
/// with no console to share, and a program of the console subsystem it started would otherwise open a window of its
/// own on the person's desktop. ([`spawn`] sets its own flags, this one among them.)
pub fn pass_only_standard_descriptors(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Clears the inherit flag of every handle this process inherited (from the Task Scheduler, a terminal, a test
/// runner): none is passed on to a child. Called first thing at start.
pub fn close_inherited_on_exec() {
    devtab_fds::mark_all_above_stderr_close_on_exec();
}

/// Windows has no file creation mask: what a file the supervisor (or the server inside it) creates may be opened
/// by comes from the access list of the folder it is created in — the state folder's lets only this user and the
/// system in ([`make_private_dir`]). Returns the mask given.
pub fn set_umask(mask: u16) -> u16 {
    mask
}

/// The number of threads of this process (a snapshot of the system's threads).
pub fn thread_count() -> Option<u32> {
    // SAFETY: plain call; the handle is checked and owned.
    let snapshot = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    // SAFETY: plain data; zeroed is a valid value, its size set below.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = u32::try_from(size_of::<THREADENTRY32>()).ok()?;
    // SAFETY: the process id of this process.
    let me = unsafe { GetCurrentProcessId() };
    let mut count = 0u32;
    // SAFETY: a snapshot handle and a writable entry with its size set.
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == me {
            count += 1;
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    }
    Some(count)
}

/// The variables Windows sets for every process and that [`replace_environment`] keeps: without `SystemRoot` a
/// process cannot load the network stack, and git, the shell of Git for Windows and the server's own code read the
/// others (the profile's folders, the temporary folder, the account's name). Compared without regard to case, as
/// Windows compares them.
pub const SYSTEM_VARIABLES: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "OS",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "USERPROFILE",
    "USERNAME",
    "USERDOMAIN",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "APPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "ALLUSERSPROFILE",
    "PUBLIC",
    "TEMP",
    "TMP",
];

/// Replaces this process's environment with `vars` and the system's own variables ([`SYSTEM_VARIABLES`]), nothing
/// else. Windows keeps a process's environment in a block of its own, changed under the process's lock
/// (`SetEnvironmentVariableW`), and the loader's own threads of a starting process never read it, so the change is
/// made whatever the number of threads; `devtabd` still makes it first thing in `main`. Always `true`.
pub fn replace_environment(vars: &[(&str, String)]) -> bool {
    let names: Vec<OsString> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| {
            !SYSTEM_VARIABLES
                .iter()
                .any(|s| name.to_str().is_some_and(|n| n.eq_ignore_ascii_case(s)))
        })
        .collect();
    for name in names {
        // SAFETY: on Windows the standard library changes the environment under its lock and the system's; see
        // the function's notes.
        unsafe { std::env::remove_var(name) };
    }
    for (name, value) in vars {
        // SAFETY: as above.
        unsafe { std::env::set_var(name, value) };
    }
    true
}

/// One process of a snapshot of the system's processes.
struct ProcessEntry {
    pid: u32,
    /// The process that started it, as the system recorded it then: that process may have ended and its id been
    /// given to another since.
    parent: u32,
    /// Its executable's file name, in lower case.
    name: String,
}

/// Every process of the system at this moment (`CreateToolhelp32Snapshot`); none when no snapshot could be taken.
fn processes() -> Vec<ProcessEntry> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    // SAFETY: plain call; the handle is checked and owned.
    let Some(snapshot) = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    // SAFETY: plain data; zeroed is a valid value, its size set below.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = u32::try_from(size_of::<PROCESSENTRY32W>()).unwrap_or(0);
    let mut all = Vec::new();
    // SAFETY: a snapshot handle and a writable entry with its size set.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        all.push(ProcessEntry {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            name: String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase(),
        });
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    }
    all
}

/// Whether the process was started by the Task Scheduler: its parent is the scheduler's service host
/// (`svchost.exe`, or `taskhostw.exe` / `taskeng.exe`), by the snapshot of the system's processes.
pub fn started_by_service_manager() -> bool {
    let all = processes();
    // SAFETY: the process id of this process.
    let me = unsafe { GetCurrentProcessId() };
    let parent = all.iter().find(|p| p.pid == me).map(|p| p.parent);
    parent
        .and_then(|parent| all.iter().find(|p| p.pid == parent))
        .is_some_and(|p| {
            matches!(
                p.name.as_str(),
                "svchost.exe" | "taskhostw.exe" | "taskeng.exe"
            )
        })
}

/// When a process started (`GetProcessTimes`), in the system's units of 100 ns; `None` when it cannot be opened.
fn started_at(pid: u32) -> Option<u64> {
    let process = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: a process handle with the right to query it and four writable times.
    let ok = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    (ok != 0).then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// The processes `pid` started that still run: those the snapshot names it the parent of and that started after it.
/// Windows gives an ended process's id to another, so an older process whose own parent ended can name an id that is
/// now `pid`'s; one that cannot be opened (another user's, an elevated one) still counts. None when `pid` cannot be
/// opened.
fn children_of(pid: u32) -> Vec<u32> {
    let Some(born) = started_at(pid) else {
        return Vec::new();
    };
    processes()
        .into_iter()
        .filter(|p| p.parent == pid && p.pid != pid)
        .filter(|p| started_at(p.pid).is_none_or(|t| t >= born))
        .map(|p| p.pid)
        .collect()
}

/// Whether a process — a terminal session's shell — has started another that still runs. Windows has no foreground
/// process group to tell what the terminal shows in front, so a shell with a child is a busy one (`terminal`).
pub fn has_child_processes(pid: u32) -> bool {
    !children_of(pid).is_empty()
}

/// The processes `pid` started that still run (see [`has_child_processes`]): which a terminal test watches end.
#[cfg(test)]
pub fn child_processes(pid: u32) -> Vec<u32> {
    children_of(pid)
}

/// A process a test watches, held open by a handle of its own so its id cannot go to another process meanwhile.
#[cfg(test)]
pub struct WatchedProcess(OwnedHandle);

#[cfg(test)]
impl WatchedProcess {
    /// A process that runs now; `None` when it ended already or cannot be opened.
    pub fn of(pid: u32) -> Option<Self> {
        use windows_sys::Win32::System::Threading::{PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
        open_process(
            pid,
            PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
        )
        .map(Self)
    }

    /// Whether it ended.
    pub fn ended(&self) -> bool {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        // SAFETY: an open process handle with the right to wait on it; a wait of no time.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }

    /// Ends it, if it still runs: a test leaves no process of its own behind, whatever it found.
    pub fn end(&self) {
        use windows_sys::Win32::System::Threading::TerminateProcess;
        // SAFETY: an open process handle with the right to terminate it.
        unsafe { TerminateProcess(self.0.as_raw_handle(), 1) };
    }
}

/// The system's name in `welcome.platform`.
pub const PLATFORM: &str = "windows";

// ---------------------------------------------------------------------------------------------------------------
// The supervisor's own console.

/// Whether a standard handle is missing: a program of the Windows subsystem started without one.
fn std_missing(which: STD_HANDLE) -> bool {
    // SAFETY: plain call; the handle is only compared.
    let handle = unsafe { GetStdHandle(which) };
    handle.is_null() || handle == INVALID_HANDLE_VALUE
}

/// `devtabd` is a program of the Windows subsystem (`main.rs`): the Task Scheduler starts it in the person's session
/// without a console window, which a program of the console subsystem would get and keep open as long as it runs
/// (closing it would end the companion). Such a program has no standard output or error of its own. Started from a
/// terminal without them, it attaches to the terminal's console (never makes one), so that `devtabd --foreground`,
/// `--help` and its errors are printed there; handles its parent gave it (a program's pipes: the tests, a pipe in
/// PowerShell) are kept. Returns `false` when stderr is still missing: no parent console (the Task Scheduler), and
/// then [`stderr_to_log`] gives it a file.
pub fn attach_console() -> bool {
    let wanted: Vec<STD_HANDLE> = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
        .into_iter()
        .filter(|&h| std_missing(h))
        .collect();
    if wanted.is_empty() {
        return true;
    }
    // SAFETY: plain call; it fails when the parent has no console (the Task Scheduler), and then nothing changes.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return false;
    }
    for which in wanted {
        if !std_missing(which) {
            continue;
        }
        let Ok(out) = OpenOptions::new().read(true).write(true).open("CONOUT$") else {
            continue;
        };
        let out = out.into_raw_handle();
        // SAFETY: a handle this process just opened; the process's standard handles keep it until the process ends.
        if unsafe { SetStdHandle(which, out) } == 0 {
            // SAFETY: still owned here: the call above did not take it.
            drop(unsafe { OwnedHandle::from_raw_handle(out) });
        }
    }
    !std_missing(STD_ERROR_HANDLE)
}

// ---------------------------------------------------------------------------------------------------------------
// A stop the person asked for.

/// The sign-in this process runs in: the id of its logon session (the token's `AuthenticationId`, unique until the
/// system starts again) and when the system started, in seconds since the epoch (to tell two starts apart).
fn sign_in() -> Option<(u64, u64)> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle of this process and a writable handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return None;
    }
    let token = owned(token)?;
    let stats = token_info(token.as_raw_handle(), TokenStatistics)?;
    // SAFETY: the buffer holds a `TOKEN_STATISTICS` the call wrote (its size checked by the call), aligned by its
    // `u64`s.
    let id = unsafe { (*stats.as_ptr().cast::<TOKEN_STATISTICS>()).AuthenticationId };
    let session = (u64::from(id.HighPart.cast_unsigned()) << 32) | u64::from(id.LowPart);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    // SAFETY: plain call.
    let up = unsafe { GetTickCount64() } / 1000;
    Some((session, now.saturating_sub(up)))
}

/// A stop the person asked for (`devtab stop`, the menu bar's Quit): the file `marker` names this sign-in. Every
/// minute the Task Scheduler starts the supervisor when it is not running (its task's repetition: Windows's
/// `KeepAlive`), which must not undo such a stop — launchd and systemd do not start a clean exit again either.
pub fn note_stopped(marker: &Path) {
    if let Some(now) = sign_in() {
        let _ = std::fs::write(marker, stop_mark(now));
    }
}

/// Whether this process ends at once, before anything else: the Task Scheduler started it (a repetition of its task)
/// while the person's stop of this sign-in holds. Any other start ends that stop: by hand, from a terminal, or the
/// task after a new sign-in; `devtab start`, `devtab init` and the relay remove the file before they ask the Task
/// Scheduler.
pub fn stays_stopped(marker: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(marker) else {
        return false;
    };
    let holds =
        started_by_service_manager() && sign_in().is_some_and(|now| stop_mark_names(&text, now));
    if !holds {
        let _ = std::fs::remove_file(marker);
    }
    holds
}

/// Started by the Task Scheduler, with no console to attach to: the supervisor's stderr is appended to `log` (in the
/// private state folder, `logs\devtabd.stderr.log`), what launchd's `StandardErrorPath` and systemd's
/// `StandardError=append:` do on the other systems. The standard library looks the handle up at every write, so this
/// holds for every line after it; nothing happens when the file cannot be opened.
pub fn stderr_to_log(log: &Path) {
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(file) = OpenOptions::new().create(true).append(true).open(log) else {
        return;
    };
    let handle = file.into_raw_handle();
    // SAFETY: an open file handle this process owns; it stays open for the life of the process as its stderr.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, handle) } == 0 {
        // SAFETY: still owned here: the call above did not take it.
        drop(unsafe { OwnedHandle::from_raw_handle(handle) });
    }
}

/// The Recycle Bin: the shell's `IFileOperation` with a progress sink that refuses, before anything is touched, an
/// item the bin cannot take — the shell would delete it for good without asking (`recycle`).
#[allow(clippy::unnecessary_wraps)] // the signature of every system's `trash`: macOS and Linux have none yet
pub fn trash() -> Option<std::sync::Arc<dyn super::Trash>> {
    Some(recycle::recycle_bin())
}

// ---------------------------------------------------------------------------------------------------------------
// Sockets.

/// Binds a listening unix socket at `name` (a file name in the current folder): made without the inherit flag, so
/// that no child gets it even for a moment.
pub fn bind_socket(name: &str) -> io::Result<UnixListener> {
    static STARTED: OnceLock<i32> = OnceLock::new();
    let started = *STARTED.get_or_init(|| {
        // SAFETY: plain data, zeroed, which the call fills.
        let mut data: WSADATA = unsafe { std::mem::zeroed() };
        // SAFETY: version 2.2 and a writable `WSADATA`; Winsock counts the starts, the standard library's too.
        unsafe { WSAStartup(0x0202, &raw mut data) }
    });
    if started != 0 {
        return Err(io::Error::other("the network stack cannot be started"));
    }
    let bytes = name.as_bytes();
    // SAFETY: plain data; zeroed is a valid value.
    let mut addr: SOCKADDR_UN = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket name too long",
        ));
    }
    addr.sun_family = AF_UNIX;
    for (to, from) in addr.sun_path.iter_mut().zip(bytes) {
        *to = i8::from_ne_bytes([*from]);
    }
    // SAFETY: plain call; the socket is checked below.
    let socket = unsafe {
        WSASocketW(
            i32::from(AF_UNIX),
            SOCK_STREAM,
            0,
            std::ptr::null(),
            0,
            WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT,
        )
    };
    if socket == INVALID_SOCKET {
        return Err(io::Error::last_os_error());
    }
    let len = i32::try_from(size_of::<u16>() + bytes.len() + 1).unwrap_or(0);
    // SAFETY: an open socket and an address of `len` bytes.
    let failed = unsafe { bind(socket, (&raw const addr).cast::<SOCKADDR>(), len) } == SOCKET_ERROR
        // SAFETY: an open, bound socket.
        || unsafe { listen(socket, 128) } == SOCKET_ERROR;
    if failed {
        let e = io::Error::last_os_error();
        // SAFETY: the socket made above, owned by nothing else.
        unsafe { closesocket(socket) };
        return Err(e);
    }
    // SAFETY: an open, listening unix socket made above, owned by nothing else from here on.
    Ok(unsafe { UnixListener::from_raw_socket(socket as u64) })
}

/// The reparse tag of the entry at `path` itself (not followed); `None` when it has none or cannot be opened.
fn reparse_tag(path: &Path) -> Option<u32> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // SAFETY: plain data; zeroed is a valid value the call overwrites.
    let mut info: FILE_ATTRIBUTE_TAG_INFO = unsafe { std::mem::zeroed() };
    let size = u32::try_from(size_of::<FILE_ATTRIBUTE_TAG_INFO>()).ok()?;
    // SAFETY: an open handle and a writable structure of `size` bytes.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size,
        )
    };
    (ok != 0 && info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0).then_some(info.ReparseTag)
}

/// Whether the entry `meta` (from `symlink_metadata` of `path`) is a unix socket: a reparse point of the socket's
/// tag.
pub fn is_socket(meta: &Metadata, path: &Path) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        && reparse_tag(path) == Some(IO_REPARSE_TAG_AF_UNIX)
}

// ---------------------------------------------------------------------------------------------------------------
// Volumes and files.

/// The root of the volume holding `path` (`C:\`, `\\server\share\`, a mounted folder).
fn volume_root(path: &Path) -> io::Result<Vec<u16>> {
    let name = wide(path.as_os_str());
    let mut root = vec![0u16; 1024];
    let len = u32::try_from(root.len()).unwrap_or(0);
    // SAFETY: `name` is NUL-terminated; `root` is writable for `len` wide characters.
    if unsafe { GetVolumePathNameW(name.as_ptr(), root.as_mut_ptr(), len) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(root)
}

/// Whether `path` is on a local volume: not a network share or a mapped network drive (file events, and so history,
/// need a local one; a network volume is read-only for the companion).
pub fn is_local_volume(path: &Path) -> io::Result<bool> {
    let root = volume_root(path)?;
    // SAFETY: `root` is NUL-terminated (the call above wrote it).
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    Ok(!matches!(
        kind,
        DRIVE_REMOTE | DRIVE_UNKNOWN | DRIVE_NO_ROOT_DIR
    ))
}

/// What the drive `letter` stands for in Windows's table of names: a disk (`\Device\HarddiskVolume3`), a network's
/// part (`\Device\LanmanRedirector\;Z:…`), a folder of another drive (`\??\C:\folder`, `subst`). `None` when it stands
/// for nothing. Neither the disk nor the server is asked, so one that does not answer holds nothing up.
pub fn drive_device(letter: char) -> Option<String> {
    let name = wide(OsStr::new(&format!("{letter}:")));
    let mut target = vec![0u16; 1024];
    let len = u32::try_from(target.len()).unwrap_or(0);
    // SAFETY: `name` is NUL-terminated; `target` is writable for `len` wide characters.
    if unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), len) } == 0 {
        return None;
    }
    // The first of a list: the newest.
    target
        .split(|&c| c == 0)
        .next()
        .map(String::from_utf16_lossy)
}

/// The bytes free for this user on the volume of `path`.
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let root = volume_root(path)?;
    let mut free = 0u64;
    // SAFETY: `root` is NUL-terminated; one writable `u64`, the other two not asked for.
    if unsafe {
        GetDiskFreeSpaceExW(
            root.as_ptr(),
            &raw mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

/// Opens `path` itself (a symlink is not followed) to ask about it, with no right to its contents.
fn open_attributes(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// Whether names in the folder `path` (or the folder of the file `path`) are case-sensitive: Windows marks it per
/// folder (`fsutil file setCaseSensitiveInfo`); by default they are not. `None` when the system cannot tell.
pub fn case_sensitive(path: &Path) -> Option<bool> {
    let folder = if path.is_dir() { path } else { path.parent()? };
    let file = open_attributes(folder).ok()?;
    // SAFETY: plain data; zeroed is a valid value the call overwrites.
    let mut info: FILE_CASE_SENSITIVE_INFO = unsafe { std::mem::zeroed() };
    let size = u32::try_from(size_of::<FILE_CASE_SENSITIVE_INFO>()).ok()?;
    // SAFETY: an open handle and a writable structure of `size` bytes.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileCaseSensitiveInfo,
            (&raw mut info).cast(),
            size,
        )
    };
    (ok != 0).then_some(info.Flags & FILE_CS_FLAG_CASE_SENSITIVE_DIR != 0)
}

/// Opens a file for reading without following a symlink (or a junction) in its last component: a reparse point
/// there is an error, never its target.
pub fn open_read_nofollow(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the last component is a symlink",
        ));
    }
    Ok(file)
}

/// Creates a new file for writing, never over anything that exists and never through a symlink in its last
/// component. Windows has no permission bits: the file takes the access list of its folder, and a `mode` only its
/// owner may open (`0o600`) makes it private (only this user and the system) when the folder's list does not.
pub fn create_new_nofollow(path: &Path, mode: u32) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if owner_only(mode) && !is_private(path) {
        set_private(path, false)?;
    }
    Ok(file)
}

/// A file's identity: its volume's serial number and its index there (`GetFileInformationByHandle` of `path`
/// itself, not followed). When the file cannot be asked, an identity no other file has, so that nothing compares
/// equal to it.
pub fn file_id(path: &Path, _meta: &Metadata) -> (u64, u64) {
    static UNKNOWN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let asked = open_attributes(path).ok().and_then(|file| {
        // SAFETY: plain data; zeroed is a valid value the call overwrites.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: an open handle and a writable structure.
        (unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) } != 0).then(
            || {
                (
                    u64::from(info.dwVolumeSerialNumber),
                    (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
                )
            },
        )
    });
    asked.unwrap_or_else(|| {
        (
            u64::MAX,
            UNKNOWN.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
        )
    })
}

/// The identity of an open file (`GetFileInformationByHandle` of its handle).
pub fn file_id_of(file: &File) -> io::Result<(u64, u64)> {
    // SAFETY: plain data; zeroed is a valid value the call overwrites.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: an open handle and a writable structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

/// When a file was last modified: seconds since 1970 and nanoseconds within that second.
pub fn mtime_parts(meta: &Metadata) -> (i64, i64) {
    let Ok(modified) = meta.modified() else {
        return (0, 0);
    };
    match modified.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => (
            i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            i64::from(d.subsec_nanos()),
        ),
        Err(e) => {
            let d = e.duration();
            let secs = -i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
            match d.subsec_nanos() {
                0 => (secs, 0),
                n => (secs - 1, 1_000_000_000 - i64::from(n)),
            }
        }
    }
}

/// The owner of the entry at `path` as the other systems' user id: 0 ([`uid`]) when it is this user, or the
/// Administrators group (what an elevated process of this user makes its files' owner); `u32::MAX` for anyone else
/// or when the owner cannot be read.
pub fn owner_uid(path: &Path, _meta: &Metadata) -> u32 {
    use windows_sys::Win32::Security::{OWNER_SECURITY_INFORMATION, PSID};
    let Some(me) = my_facts().map(|f| f.user.as_str()) else {
        return u32::MAX;
    };
    let name = wide(path.as_os_str());
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated; only the owner is asked for; `owner` points into `descriptor`, a
    // `LocalAlloc`ed descriptor freed below.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &raw mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if rc != ERROR_SUCCESS {
        return u32::MAX;
    }
    let descriptor = Local(descriptor);
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `owner` points into `descriptor`, alive here; `text` receives a `LocalAlloc`ed string.
    if unsafe { ConvertSidToStringSidW(owner, &raw mut text) } == 0 {
        return u32::MAX;
    }
    let text = Local(text.cast());
    let owner = from_wide_ptr(text.0.cast());
    drop(descriptor);
    if owner == me || owner == "S-1-5-32-544" {
        0
    } else {
        u32::MAX
    }
}

/// Whether the person may write the file: it is not read-only, and this process can open it for writing (its
/// access list allows it; nothing is written, the file is not truncated).
pub fn writable_by_me(path: &Path, meta: &Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_READONLY == 0
        && OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .is_ok()
}

/// Gives `file` the read-only attribute of `meta` (Windows's permission bits; the access list comes from the
/// folder).
pub fn keep_permissions(file: &File, meta: &Metadata) -> io::Result<()> {
    file.set_permissions(meta.permissions())
}

/// Gives the file at `path` the permission bits `mode`: on Windows "read-only" (no write bit for the owner), and a
/// private file (see [`create_new_nofollow`]) given bits for others takes its folder's access list again.
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(mode & 0o200 == 0);
    std::fs::set_permissions(path, permissions)?;
    if !owner_only(mode) && is_private(path) {
        set_inherited(path)?;
    }
    Ok(())
}

/// The permission bits of a file, as far as Windows has them: 0o444 for a read-only one, else 0o644.
pub fn mode_of(meta: &Metadata) -> u32 {
    if meta.permissions().readonly() {
        0o444
    } else {
        0o644
    }
}

/// Whether `meta` (followed, of `path`) is a file Windows runs: a regular file whose extension is one of
/// `PATHEXT` (`.exe`, `.cmd`, `.bat`, `.com` when it is not set).
pub fn is_executable(path: &Path, meta: &Metadata) -> bool {
    if !meta.is_file() {
        return false;
    }
    let Some(ext) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    let list = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    list.split(';')
        .filter_map(|e| e.strip_prefix('.'))
        .any(|e| e.eq_ignore_ascii_case(ext))
}

/// Whether git runs the file `meta` (of `path`) as a hook: Git for Windows runs any regular file there (it reads the
/// first line to choose the interpreter), executable bit or not.
pub fn runs_as_hook(_path: &Path, meta: &Metadata) -> bool {
    meta.is_file()
}

/// The name of a program's executable file: `git` is `git.exe`.
pub fn executable_name(name: &str) -> std::borrow::Cow<'_, str> {
    if Path::new(name).extension().is_some() {
        std::borrow::Cow::Borrowed(name)
    } else {
        std::borrow::Cow::Owned(format!("{name}.exe"))
    }
}

/// The access list of the companion's private folders: protected (nothing inherited from above), full control for
/// this user and the system, inherited by everything inside.
fn private_sddl(container: bool) -> Option<String> {
    let me = &my_facts()?.user;
    let inherit = if container { "OICI" } else { "" };
    Some(format!("D:P(A;{inherit};FA;;;{me})(A;{inherit};FA;;;SY)"))
}

/// Whether only this user and the system may open `path`: every entry of its access list allows one of them, and
/// one allows this user (inherited entries count: a file in the private state folder is private).
fn is_private(path: &Path) -> bool {
    let Some(me) = my_facts().map(|f| f.user.as_str()) else {
        return false;
    };
    let name = wide(path.as_os_str());
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated; only the access list is asked for; `descriptor` receives a `LocalAlloc`ed
    // descriptor.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if rc != ERROR_SUCCESS {
        return false;
    }
    let descriptor = Local(descriptor);
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: a valid descriptor; `text` receives a `LocalAlloc`ed string.
    if unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor.0,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &raw mut text,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return false;
    }
    let text = Local(text.cast());
    private_list(&from_wide_ptr(text.0.cast()), me)
}

/// Whether an access list in the security descriptor language (`D:PAI(A;OICI;FA;;;S-1-5-…)…`) lets in only `me` and
/// the system, and `me`.
fn private_list(sddl: &str, me: &str) -> bool {
    let Some(list) = sddl.strip_prefix("D:") else {
        return false;
    };
    let entries: Vec<Vec<&str>> = list
        .split('(')
        .skip(1)
        .map(|e| e.trim_end_matches(')').split(';').collect())
        .collect();
    !entries.is_empty()
        && entries
            .iter()
            .all(|e| e.len() == 6 && e[0] == "A" && (e[5] == me || e[5] == "SY"))
        && entries.iter().any(|e| e[5] == me)
}

/// Sets [`private_sddl`] on `path`.
fn set_private(path: &Path, container: bool) -> io::Result<()> {
    let sddl = private_sddl(container)
        .ok_or_else(|| io::Error::other("this process's user is unknown"))?;
    let text = wide(OsStr::new(&sddl));
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `text` is NUL-terminated; `descriptor` receives a `LocalAlloc`ed descriptor.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let descriptor = Local(descriptor);
    let mut present = 0;
    let mut defaulted = 0;
    let mut dacl = std::ptr::null_mut();
    // SAFETY: a valid descriptor; the access list pointer points into it.
    if unsafe {
        GetSecurityDescriptorDacl(
            descriptor.0,
            &raw mut present,
            &raw mut dacl,
            &raw mut defaulted,
        )
    } == 0
        || present == 0
    {
        return Err(io::Error::last_os_error());
    }
    let name = wide(path.as_os_str());
    // SAFETY: `name` is NUL-terminated; `dacl` points into `descriptor`, alive here.
    let rc = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            dacl,
            std::ptr::null(),
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(
            i32::try_from(rc).unwrap_or(i32::MAX),
        ))
    }
}

/// Whether permission bits `mode` let only the owner in (no bit for the group or others).
#[allow(clippy::verbose_bit_mask)] // reads as the permission bits it tests
fn owner_only(mode: u32) -> bool {
    mode & 0o077 == 0
}

/// Gives `path` back the access list of its folder: no entries of its own, the inherited ones not blocked.
fn set_inherited(path: &Path) -> io::Result<()> {
    // An empty list: the header alone (`ACL` is 8 bytes), aligned for it.
    let mut empty = [0u32; 2];
    let acl: *mut ACL = empty.as_mut_ptr().cast();
    // SAFETY: `acl` points to 8 writable bytes, enough for an empty list of this revision.
    if unsafe { InitializeAcl(acl, 8, ACL_REVISION) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let name = wide(path.as_os_str());
    // SAFETY: `name` is NUL-terminated; `acl` is the list made above, alive here.
    let rc = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            acl,
            std::ptr::null(),
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(
            i32::try_from(rc).unwrap_or(i32::MAX),
        ))
    }
}

/// Makes `dir` (a folder that exists, not a symlink) private: only this user and the system may open it or anything
/// inside, which inherits the list. Left as it is when it already is.
pub fn make_private_dir(dir: &Path, _meta: &Metadata) -> io::Result<()> {
    if is_private(dir) {
        return Ok(());
    }
    set_private(dir, true)
}

/// Makes the file at `path` private: only this user and the system may open it.
pub fn make_private_file(path: &Path, _meta: &Metadata) -> io::Result<()> {
    if is_private(path) {
        return Ok(());
    }
    set_private(path, false)
}

/// The permission bits `devtab doctor` shows for `path`: Windows has none, so a private folder (only this user and
/// the system may open it) shows as 0700, a private file as 0600, anything else as 0755 or 0644.
pub fn privacy_mode(path: &Path, meta: &Metadata) -> u32 {
    match (is_private(path), meta.is_dir()) {
        (true, true) => 0o700,
        (true, false) => 0o600,
        (false, true) => 0o755,
        (false, false) => 0o644,
    }
}

/// Opens a file with `options`; a file it creates takes the access list of its folder (the state folder's is
/// private).
pub fn open_private(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    options.open(path)
}

/// Creates a folder: it takes the access list of its parent, and a `mode` only its owner may open (`0o700`) makes it
/// private (only this user and the system, and what is made inside).
pub fn create_dir_with_mode(dir: &Path, mode: u32) -> io::Result<()> {
    std::fs::create_dir(dir)?;
    if owner_only(mode) {
        set_private(dir, true)?;
    }
    Ok(())
}

/// Makes a symlink at `link` to the file `target` (tests and fixtures; Windows asks for the right to make symlinks:
/// an administrator, or developer mode).
pub fn symlink_file(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

/// Makes a symlink at `link` to the folder `target` (tests and fixtures).
pub fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

/// Random bytes from the system's generator (`BCryptGenRandom` with the system's preferred one); `None` when it
/// fails.
pub fn random_bytes(out: &mut [u8]) -> Option<()> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let len = u32::try_from(out.len()).ok()?;
    // SAFETY: `out` is writable for `len` bytes; no algorithm handle with the system's preferred generator.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            out.as_mut_ptr(),
            len,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status == 0).then_some(())
}

/// Milliseconds the machine has been awake since it started: the unbiased interrupt time, which leaves out the time
/// the machine slept or hibernated (the standard library's monotonic clock, the performance counter, does not).
pub fn awake_ms() -> u64 {
    use windows_sys::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
    let mut hundreds_of_ns: u64 = 0;
    // SAFETY: the out pointer is to a local `u64`; the call only writes it. It fails only on a null pointer.
    unsafe {
        QueryUnbiasedInterruptTime(&raw mut hundreds_of_ns);
    }
    hundreds_of_ns / 10_000
}

// ---------------------------------------------------------------------------------------------------------------
// The system's folders, the browsers, starting a browser.

/// The system's folders that never hold a project or a trusted folder (§5.2, §3.7), on a Windows installed on `C:`
/// (the default; one elsewhere is a later step). The rules that use them are in `policy::roots` and
/// `policy::locations`.
pub mod folders {
    /// Folders under the home folder that never hold a project, nor are trusted, nor anything inside them.
    pub const PRIVATE_IN_HOME: &[&str] = &[
        "AppData", ".ssh", ".gnupg", ".config", ".aws", ".kube", ".azure",
    ];
    /// Folders under the home folder that are never trusted themselves (they are synced, downloads land in them).
    pub const SYNCED_IN_HOME: &[&str] = &["Desktop", "Documents", "Downloads", "OneDrive"];
    /// System folders that never hold a project.
    pub const SYSTEM_WITHOUT_PROJECTS: &[&str] = &[
        r"C:\Windows",
        r"C:\Program Files",
        r"C:\Program Files (x86)",
        r"C:\ProgramData",
        r"C:\$Recycle.Bin",
        r"C:\System Volume Information",
        r"C:\Recovery",
    ];
    /// System folders that are never trusted, nor anything inside them.
    pub const SYSTEM_NEVER_TRUSTED: &[&str] = &[
        r"C:\Windows",
        r"C:\Program Files",
        r"C:\Program Files (x86)",
        r"C:\ProgramData",
        r"C:\$Recycle.Bin",
        r"C:\System Volume Information",
        r"C:\Recovery",
        r"C:\PerfLogs",
    ];
    /// The folder of all the accounts' home folders.
    pub const HOMES: &str = r"C:\Users";
    /// Where other volumes are: on Windows each has a drive letter of its own, so no folder stands for them.
    pub const VOLUMES: &str = r"\\?\Volume";
    /// The `PATH` of the companion's git and the hooks it runs when no environment was captured (§6.3): Git for
    /// Windows's own folders (its `git`, then its shell and tools for the hooks), then the system's.
    pub const DEFAULT_TOOL_PATH: &[&str] = &[
        r"C:\Program Files\Git\cmd",
        r"C:\Program Files\Git\usr\bin",
        r"C:\Program Files\Git\bin",
        r"C:\Windows\System32",
        r"C:\Windows",
        r"C:\Windows\System32\WindowsPowerShell\v1.0",
    ];
    /// The git the companion runs when the captured `PATH` holds none: Git for Windows in its default place.
    pub const DEFAULT_GIT: &str = r"C:\Program Files\Git\cmd\git.exe";
    /// Secret places under the home folder: an open file inside one, or one of them, is read-only.
    pub const SECRET_IN_HOME: &[&str] = &[
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
        ".azure",
        ".docker/config.json",
        ".config/gh",
        ".config/gcloud",
        ".git-credentials",
        "AppData/Roaming/gh",
        "AppData/Roaming/gcloud",
        "AppData/Roaming/Microsoft/Credentials",
        "AppData/Roaming/Microsoft/Protect",
        "AppData/Local/Microsoft/Credentials",
        // The browsers' data folders.
        "AppData/Local/Google",
        "AppData/Local/Chromium",
        "AppData/Local/BraveSoftware",
        "AppData/Local/Microsoft/Edge",
        "AppData/Local/Vivaldi",
        "AppData/Roaming/Mozilla",
        "AppData/Local/Mozilla",
    ];
    /// Files under the home folder that run by themselves (a shell's start-up files, git's configuration).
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
        "Documents/WindowsPowerShell/Microsoft.PowerShell_profile.ps1",
        "Documents/PowerShell/Microsoft.PowerShell_profile.ps1",
    ];
    /// Folders under the home folder whose files run by themselves (the Startup folder, PowerShell's modules).
    pub const EXECUTES_FOLDERS_IN_HOME: &[&str] = &[
        "AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup",
        "Documents/WindowsPowerShell",
        "Documents/PowerShell",
        // The shells of Git for Windows and of other unix tools read these too.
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

    /// How the profile folders are found: by the data folder's listing (a listing refused is looked into by name).
    pub const PROFILE_SEARCH: crate::sys::ProfileSearch = crate::sys::ProfileSearch::List;
    /// Who keeps a data folder closed, as a sentence names it.
    pub const CLOSED_BY: &str = devtab_companion_api::platform::DATA_CLOSED_BY;

    /// A browser's data folder (the one holding `Local State` and the profile folders), relative to the home folder.
    pub fn data_in_home(kind: BrowserKind) -> &'static str {
        match kind {
            BrowserKind::Chrome => r"AppData\Local\Google\Chrome\User Data",
            BrowserKind::Edge => r"AppData\Local\Microsoft\Edge\User Data",
            BrowserKind::Brave => r"AppData\Local\BraveSoftware\Brave-Browser\User Data",
            BrowserKind::Vivaldi => r"AppData\Local\Vivaldi\User Data",
            BrowserKind::Chromium => r"AppData\Local\Chromium\User Data",
            BrowserKind::Firefox => devtab_companion_api::platform::FIREFOX_DATA_IN_HOME[0],
        }
    }

    /// The browser's executable, relative to a folder of programs.
    pub fn executable_in_apps(kind: BrowserKind) -> &'static str {
        match kind {
            BrowserKind::Chrome => r"Google\Chrome\Application\chrome.exe",
            BrowserKind::Edge => r"Microsoft\Edge\Application\msedge.exe",
            BrowserKind::Brave => r"BraveSoftware\Brave-Browser\Application\brave.exe",
            BrowserKind::Vivaldi => r"Vivaldi\Application\vivaldi.exe",
            BrowserKind::Chromium => r"Chromium\Application\chrome.exe",
            BrowserKind::Firefox => r"Mozilla Firefox\firefox.exe",
        }
    }

    /// What stands for the browser's application where macOS has a bundle identifier: Windows has none, so it is
    /// the executable's file name (what the helper lets bring a window forward).
    pub fn bundle_id(kind: BrowserKind) -> &'static str {
        match kind {
            BrowserKind::Chrome | BrowserKind::Chromium => "chrome.exe",
            BrowserKind::Edge => "msedge.exe",
            BrowserKind::Brave => "brave.exe",
            BrowserKind::Vivaldi => "vivaldi.exe",
            BrowserKind::Firefox => "firefox.exe",
        }
    }

    /// The folders of programs searched for a browser, for the home folder `home`: `C:\Program Files`,
    /// `C:\Program Files (x86)`, then the person's own `AppData\Local` (browsers installed for one person go
    /// there). A debug build takes them from `DEVTAB_APPLICATIONS` (folders separated by `;`) when it is set.
    pub fn applications(home: &Path) -> Vec<PathBuf> {
        if cfg!(debug_assertions)
            && let Some(list) = crate::env::inherited::var_os("DEVTAB_APPLICATIONS")
        {
            return std::env::split_paths(&list)
                .filter(|p| p.is_absolute())
                .collect();
        }
        vec![
            PathBuf::from(r"C:\Program Files"),
            PathBuf::from(r"C:\Program Files (x86)"),
            home.join(r"AppData\Local"),
        ]
    }
}

/// Starts a browser executable with `args`, each one argument (no shell), with no standard input, output or error
/// and its own folder as the current one; the supervisor does not wait for it (a thread reaps it). It is not put in
/// a job of the supervisor's: the browser outlives it (it leaves a job the supervisor runs in, when that job lets
/// it). A browser already running takes the command line over and the started process exits at once.
/// `CREATE_NO_WINDOW`, which Windows ignores for a program with windows of its own (every browser), is there for
/// every child of the supervisor alike.
pub fn launch(exe: &Path, args: &[String]) -> io::Result<u32> {
    use std::os::windows::process::CommandExt as _;
    let start = |flags: u32| {
        let mut command = Command::new(exe);
        crate::env::inherited::restore(&mut command)
            .args(args)
            .current_dir(exe.parent().unwrap_or(Path::new(r"C:\")))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    let mut child =
        match start(CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW) {
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED.cast_signed()) => {
                start(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)?
            }
            other => other?,
        };
    let pid = child.id();
    let _ = std::thread::Builder::new()
        .name("browser-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(pid)
}

/// Starts `command` (its program, arguments and folder set) as [`launch`] starts a browser: the environment
/// `devtabd` was started with, no standard input, output or error, a process group of its own, out of the
/// supervisor's job when that job lets it; not waited for beyond its start (a thread reaps it).
fn start_detached(command: &mut Command) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    crate::env::inherited::restore(command)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = match command
        .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW)
        .spawn()
    {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED.cast_signed()) => command
            .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
            .spawn()?,
        other => other?,
    };
    let _ = std::thread::Builder::new()
        .name("opener-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

/// `explorer.exe` of the system's folder (`%SystemRoot%`, else `C:\Windows`).
fn explorer() -> PathBuf {
    crate::env::inherited::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("explorer.exe")
}

/// The argument that makes `explorer.exe` show a file selected in its folder: `/select,` and the path in quotes, as
/// one piece of the command line. Explorer reads its command line in its own way, and a path with a space quoted the
/// standard way would not be found; a path of Windows never holds a `"`.
pub(crate) fn select_argument(path: &Path) -> OsString {
    let mut argument = OsString::from("/select,\"");
    argument.push(path.as_os_str());
    argument.push("\"");
    argument
}

/// Shows `path` (canonical, existing) in File Explorer: `explorer.exe /select,"<file>"`, or `explorer.exe <folder>`.
/// Explorer's exit code does not tell a failure, so it is not looked at.
pub fn reveal(path: &Path) -> Result<(), super::Unavailable> {
    use std::os::windows::process::CommandExt as _;
    let folder = std::fs::metadata(path).is_ok_and(|m| m.is_dir());
    let program = super::stand_in("DEVTAB_REVEALER").unwrap_or_else(explorer);
    let mut command = Command::new(&program);
    if folder {
        command.arg(path);
    } else {
        command.raw_arg(select_argument(path));
    }
    command.current_dir(program.parent().unwrap_or(Path::new(r"C:\")));
    start_detached(&mut command).map_err(|_| super::Unavailable::Failed)
}

/// The debug build's stand-in for `ShellExecuteW`: started with the one argument, not waited for.
fn start_stand_in(program: &Path, argument: &OsStr) -> Result<(), super::Unavailable> {
    let mut command = Command::new(program);
    command
        .arg(argument)
        .current_dir(program.parent().unwrap_or(Path::new(r"C:\")));
    start_detached(&mut command).map_err(|_| super::Unavailable::Failed)
}

/// `ShellExecuteW` with the verb `open`: the shell of Windows gives `target` (an address, or a file's canonical
/// path) to the program its association names, in `folder` — never `cmd /c start`, never a command line.
fn shell_open(target: &OsStr, folder: Option<&Path>) -> Result<(), super::Unavailable> {
    let verb = wide(OsStr::new("open"));
    let target = wide(target);
    let folder = folder.map(|f| wide(f.as_os_str()));
    // SAFETY: the verb, the target and the folder are NUL-terminated wide strings that outlive the call; no window,
    // no parameters and (when none is given) no folder are allowed as null; nothing is kept past the call.
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            folder.as_ref().map_or(std::ptr::null(), Vec::as_ptr),
            SW_SHOWNORMAL,
        )
    };
    super::shell_execute_outcome(code.addr())
}

/// Opens an `http` or `https` address (checked by the caller) in the default browser: `ShellExecuteW` gives it to
/// the program the association of its scheme names.
pub fn open_address(url: &str) -> Result<(), super::Unavailable> {
    if let Some(stand_in) = super::stand_in("DEVTAB_URL_OPENER") {
        return start_stand_in(&stand_in, OsStr::new(url));
    }
    shell_open(OsStr::new(url), None)
}

/// Hands a file (canonical, existing) to the default program for its type: `ShellExecuteW` with the file's folder
/// as the current one. What runs is the association's choice — for a program or a script, the file itself.
pub fn open_file(path: &Path) -> Result<(), super::Unavailable> {
    if let Some(stand_in) = super::stand_in("DEVTAB_FILE_OPENER") {
        return start_stand_in(&stand_in, path.as_os_str());
    }
    shell_open(path.as_os_str(), path.parent())
}

/// The system's entries "Open With" and links: the helper's item (a folder holding `devtab-open.exe` and a
/// description of the entry), where `devtab integrate on` puts it, and the registrar that writes the person's
/// classes in the registry.
pub mod integration {
    use std::path::{Path, PathBuf};

    /// The helper's item of "Open With": its folder name, its identifier, the executable inside it.
    pub const OPEN_WITH_ITEM: &str = "DevTab.Dev Open";
    pub const OPEN_WITH_ID: &str = "dev.devtab.open";
    pub const HELPER_IN_ITEM: &str = "devtab-open.exe";
    /// The helper's item of links: the same executable, declaring only the scheme.
    pub const LINK_ITEM: &str = "DevTab.Dev Link";
    pub const LINK_ID: &str = "dev.devtab.link";
    /// Where `on` puts the items, relative to the home folder: the person's own programs folder.
    pub const PLACE_IN_HOME: &str = r"AppData\Local\Programs\DevTab.Dev";
    /// The folder next to `devtabd` that holds the assembled items.
    pub const ASSEMBLED_IN: &str = "helpers.noindex";
    /// Whether `devtab init` copies a placed helper again when it is not the build next to `devtabd` (compared file
    /// by file with the assembled one): here an older install's helper keeps working otherwise but does what its own
    /// build did (a console window for its `schtasks`), and the copy is the assembled one as it is, plus the
    /// registration's note, which is carried into the new copy.
    pub const COPIED_AGAIN_BY_INIT: bool = true;
    /// What the registrar writes into a placed item (`registry.rs`: the keys it created, which `off` removes once
    /// empty): kept when the item is copied again.
    pub const REGISTRAR_NOTES: &[&str] = &[REGISTRY_NOTE];
    pub const REGISTRY_NOTE: &str = "devtab-registry.txt";
    /// The item's description inside its folder: `id=…`, then `scheme=…` or `types=…` (extensions, separated by
    /// spaces), one per line.
    pub const DESCRIPTION: &str = "devtab-item.txt";

    /// One line `name=value` of an item's description.
    pub(super) fn described(item: &Path, name: &str) -> Option<String> {
        if !std::fs::symlink_metadata(item).is_ok_and(|m| m.file_type().is_dir()) {
            return None;
        }
        let file = item.join(DESCRIPTION);
        if !std::fs::symlink_metadata(&file)
            .is_ok_and(|m| m.file_type().is_file() && m.len() < 64 * 1024)
        {
            return None;
        }
        let text = std::fs::read_to_string(file).ok()?;
        text.lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == name)
            .map(|(_, v)| v.trim().to_owned())
    }

    /// The identifier an item declares, read without following a symlink; `None` when there is none.
    pub fn item_id(item: &Path) -> Option<String> {
        described(item, "id")
    }

    /// The registrar of the person's classes in the registry.
    pub fn registrar() -> std::sync::Arc<dyn super::super::Registrar> {
        std::sync::Arc::new(super::registry::Classes)
    }

    /// The executable of the item `item`.
    pub fn helper_in(item: &Path) -> PathBuf {
        item.join(HELPER_IN_ITEM)
    }
}

/// The messages for the person, kept for a tray program (none yet on Windows).
static MAILBOX: super::mailbox::Mailbox = super::mailbox::Mailbox::new();

/// Tells the person something outside the terminal. Windows has no program of the companion that shows a
/// notification yet (the tray icon is a later step): the message is recorded, and waits two minutes for a program
/// that asks for it with `menu-bar`. Returns whether it will be shown: such a program asked within ten seconds.
pub fn notify(title: &str, body: &str) -> bool {
    MAILBOX.notify(title, body)
}

/// The messages waiting, oldest first, taken: each is given once.
pub fn take_notifications() -> Vec<(String, String)> {
    MAILBOX.take()
}

/// The messages waiting, oldest first, left in place.
pub fn recorded_notifications() -> Vec<(String, String)> {
    MAILBOX.recorded()
}

/// A pipe both ends of which are inheritable: what the tests of [`pass_only_standard_descriptors`] hold while
/// they start a child.
#[cfg(test)]
pub fn inheritable_pipe() -> (OwnedHandle, OwnedHandle) {
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Pipes::CreatePipe;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let mut read: HANDLE = std::ptr::null_mut();
    let mut write: HANDLE = std::ptr::null_mut();
    // SAFETY: two writable handles and attributes that ask for inheritable ends.
    let ok = unsafe { CreatePipe(&raw mut read, &raw mut write, &raw const attributes, 0) };
    assert_ne!(ok, 0, "CreatePipe: {}", io::Error::last_os_error());
    (owned(read).unwrap(), owned(write).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_selects_a_file_with_its_path_in_quotes() {
        assert_eq!(
            select_argument(Path::new(r"C:\Users\a b\notes.txt")),
            OsString::from(r#"/select,"C:\Users\a b\notes.txt""#)
        );
        assert!(explorer().ends_with("explorer.exe"));
    }

    #[test]
    fn browsers_are_found_only_under_the_roots_given() {
        use devtab_companion_api::admin::BrowserKind;
        let home = Path::new(r"C:\Users\someone");
        assert_eq!(
            home.join(browsers::data_in_home(BrowserKind::Chrome)),
            Path::new(r"C:\Users\someone\AppData\Local\Google\Chrome\User Data")
        );
        assert_eq!(
            browsers::data_in_home(BrowserKind::Firefox),
            r"AppData\Roaming\Mozilla\Firefox"
        );
        for kind in BrowserKind::CHROMIUM
            .into_iter()
            .chain([BrowserKind::Firefox])
        {
            assert!(
                kind == BrowserKind::Firefox
                    || browsers::data_in_home(kind).starts_with(r"AppData\Local\")
            );
            assert!(
                Path::new(browsers::executable_in_apps(kind))
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe")),
                "{kind:?}"
            );
            assert!(devtab_companion_api::open::valid_bundle_id(
                browsers::bundle_id(kind)
            ));
        }
    }

    #[test]
    fn an_item_s_identifier_is_read_from_its_description_never_through_a_symlink() {
        let dir = std::env::temp_dir().join(format!("devtabd-item-{}", std::process::id()));
        let item = dir.join(integration::OPEN_WITH_ITEM);
        std::fs::create_dir_all(&item).unwrap();
        std::fs::write(
            item.join(integration::DESCRIPTION),
            "id=dev.devtab.open\ntypes=.txt .md\n",
        )
        .unwrap();
        assert_eq!(
            integration::item_id(&item).as_deref(),
            Some(integration::OPEN_WITH_ID)
        );
        if symlink_dir(&item, &dir.join("link")).is_ok() {
            assert_eq!(integration::item_id(&dir.join("link")), None);
        }
        assert_eq!(integration::item_id(&dir.join("missing")), None);
        assert!(integration::helper_in(&item).ends_with(r"DevTab.Dev Open\devtab-open.exe"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn free_space_identity_and_reading_without_following_a_symlink() {
        assert!(free_bytes(&std::env::temp_dir()).unwrap() > 0);
        let dir = std::env::temp_dir().join(format!("devtabd-sys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f"), b"x").unwrap();
        std::fs::write(dir.join("g"), b"x").unwrap();
        assert!(open_read_nofollow(&dir.join("f")).is_ok());
        let meta = std::fs::symlink_metadata(dir.join("f")).unwrap();
        let id = file_id(&dir.join("f"), &meta);
        assert_eq!(id, file_id(&dir.join("f"), &meta));
        assert_ne!(id, file_id(&dir.join("g"), &meta));
        assert_ne!(
            file_id(&dir.join("none"), &meta),
            file_id(&dir.join("none"), &meta)
        );
        if symlink_file(&dir.join("f"), &dir.join("l")).is_ok() {
            assert!(open_read_nofollow(&dir.join("l")).is_err());
            assert_ne!(file_id(&dir.join("l"), &meta), id);
        }
        assert!(create_new_nofollow(&dir.join("f"), 0o600).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_socket_pair_reports_this_process_its_user_and_its_level() {
        let (a, _b) = UnixStream::pair().unwrap();
        let cred = peer_cred(&a).unwrap();
        assert_eq!(cred.uid, uid());
        assert_eq!(cred.pid, i32::try_from(std::process::id()).unwrap());
        assert!(cred.token.known);
        assert_eq!(sandboxed(cred.token), Some(false));
        let exe = process_path(cred.pid).unwrap();
        assert_eq!(
            exe.canonicalize().unwrap(),
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
    }

    #[test]
    fn a_low_level_or_a_container_counts_as_sandboxed() {
        let token = |integrity, app_container| AuditToken {
            known: true,
            integrity,
            app_container,
        };
        assert_eq!(sandboxed(token(0x1000, false)), Some(true));
        assert_eq!(sandboxed(token(0x2000, true)), Some(true));
        assert_eq!(sandboxed(token(0x2000, false)), Some(false));
        assert_eq!(sandboxed(token(0x3000, false)), Some(false));
        assert_eq!(sandboxed(AuditToken::default()), None);
    }

    #[test]
    fn the_current_folder_and_the_console_of_a_process() {
        let me = i32::try_from(std::process::id()).unwrap();
        let cwd = process_cwd(me).unwrap();
        assert_eq!(
            cwd.canonicalize().unwrap(),
            std::env::current_dir().unwrap().canonicalize().unwrap()
        );
        assert!(has_controlling_tty(me).is_some());
        assert!(process_cwd(-5).is_none());
        assert!(user_shell().is_none());
    }

    #[test]
    fn volume_queries_answer_for_the_temporary_directory() {
        assert!(is_local_volume(&std::env::temp_dir()).unwrap());
        assert_eq!(case_sensitive(&std::env::temp_dir()), Some(false));
        let drive = std::env::temp_dir().to_string_lossy().chars().next();
        let device = drive_device(drive.unwrap()).unwrap();
        assert!(device.starts_with(r"\Device\HarddiskVolume"), "{device}");
        assert!(drive_device('!').is_none());
        assert!(thread_count().is_some_and(|n| n >= 1));
    }

    #[test]
    fn a_private_folder_lets_in_this_user_and_the_system_only_and_its_files_inherit_it() {
        let dir = std::env::temp_dir().join(format!("devtabd-private-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_private(&dir));
        make_private_dir(&dir, &std::fs::metadata(&dir).unwrap()).unwrap();
        assert!(is_private(&dir));
        std::fs::write(dir.join("f"), b"x").unwrap();
        assert!(is_private(&dir.join("f")));
        assert_eq!(privacy_mode(&dir, &std::fs::metadata(&dir).unwrap()), 0o700);
        assert_eq!(
            privacy_mode(&dir.join("f"), &std::fs::metadata(dir.join("f")).unwrap()),
            0o600
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_access_list_is_private_when_it_lets_in_only_this_user_and_the_system() {
        let me = "S-1-5-21-1-2-3-1001";
        assert!(private_list(
            "D:PAI(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;SY)",
            me
        ));
        assert!(private_list("D:AI(A;ID;FA;;;S-1-5-21-1-2-3-1001)", me));
        assert!(!private_list("D:PAI(A;OICI;FA;;;SY)", me));
        assert!(!private_list(
            "D:PAI(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;BA)",
            me
        ));
        assert!(!private_list(
            "D:(D;;FA;;;WD)(A;;FA;;;S-1-5-21-1-2-3-1001)",
            me
        ));
        assert!(!private_list("D:", me));
    }

    #[test]
    fn a_stop_holds_for_the_sign_in_it_names_only() {
        // The text's rules are `stop_mark_names`'s (tested with it); this process's own sign-in reads back as itself.
        let mine = sign_in().unwrap();
        assert!(stop_mark_names(&stop_mark(mine), sign_in().unwrap()));
    }

    #[test]
    fn a_stop_marker_never_holds_a_start_by_anything_but_the_task_scheduler() {
        let dir = std::env::temp_dir().join(format!("devtab-stopped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("stopped");
        assert!(!stays_stopped(&marker));
        note_stopped(&marker);
        assert!(marker.is_file());
        // The test runner started this process, not the Task Scheduler: the stop is over, the file gone.
        assert!(!stays_stopped(&marker));
        assert!(!marker.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_child_s_job_ends_with_everything_it_started() {
        let mut command = Command::new("cmd.exe");
        command.args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"]);
        new_process_group(&mut command);
        let mut child = spawn(&mut command).unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        assert!(group_alive(pid));
        kill_group(pid);
        let _ = child.wait().unwrap();
        assert!(!group_alive(pid));
    }
}
