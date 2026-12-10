//! The seam of a session's pseudo terminal: where the PTY of a shell the page opens comes from. The default is
//! `portable-pty` (the server's own PTY crate, at its version); the tests have a stand-in that the test feeds.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// What to start in a new PTY. Built only by the supervisor (`terminal::shell`): never a program, an argument or a
/// variable a request named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtyRequest {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// The program's whole environment: nothing is inherited beyond this.
    pub env: Vec<(OsString, OsString)>,
    pub columns: u16,
    pub rows: u16,
}

/// Where starting a PTY failed: opening the pseudo terminal, or starting the program in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtyStage {
    Open,
    Spawn,
}

pub trait PtyHost: Send + Sync {
    fn spawn(&self, request: &PtyRequest) -> Result<Box<dyn Pty>, PtyStage>;
}

pub trait Pty: Send + Sync {
    /// Reads output into `buf` (at most its length); Ok(0) — the program's side closed.
    fn read(&self, buf: &mut [u8]) -> io::Result<usize>;
    fn write(&self, bytes: &[u8]) -> io::Result<()>;
    fn resize(&self, columns: u16, rows: u16) -> io::Result<()>;
    /// SIGHUP to the program's process group (Windows: close the pseudo console, which ends what runs in it).
    fn hang_up(&self);
    /// SIGKILL to the group (Windows: terminate the program).
    fn kill(&self);
    /// Waits for the program to end; its exit code ([`exit_code`]), None when a signal ended it.
    fn wait(&self) -> Option<i64>;
    fn pid(&self) -> Option<u32>;
    /// The process the terminal shows in front: on unix the PTY's foreground process group leader; Windows has none.
    fn foreground(&self) -> Option<u32>;
    /// Whether what the PTY gives after its session closed must still be read and dropped (asked before each read): a
    /// pseudo console (Windows) closes only once its last output is read; on macOS a program that leads a session
    /// cannot finish exiting, not even after SIGKILL, while its terminal holds unread output.
    fn read_to_close(&self) -> bool {
        false
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A program's exit code as the system gives it, None when a signal ended it: 0–255 on macOS and Linux; on Windows
/// the process's exit code, an unsigned 32-bit number, kept whole (`0xC000013A`, a console's Ctrl+C, is 3221225786).
pub fn exit_code(status: &portable_pty::ExitStatus) -> Option<i64> {
    if status.signal().is_some() {
        None
    } else {
        Some(i64::from(status.exit_code()))
    }
}

/// PTYs of the system through `portable-pty` 0.9.0. The program starts in a session of its own with the PTY as its
/// controlling terminal (so its pid is its process group's id), its environment is the request's alone
/// (`env_clear`), and in the child, before exec, `portable-pty` closes every descriptor above 2 it finds in
/// `/dev/fd`: the shell inherits none of the supervisor's sockets and logs (`the_shell_inherits_no_descriptor`).
///
/// On Windows the PTY is a pseudo console (`ConPTY`, Windows 10 1809 and later): the program is started without
/// inheriting any handle (`CreateProcessW` with no inheritance), and what it writes reaches the reader as the pseudo
/// console paints it again, not byte for byte. The console's output ends only when it is closed (dropping the master
/// calls `ClosePseudoConsole`), which also ends every program attached to it: the session closes it on a hang-up
/// and once its program ended. `portable-pty` asks it to take the cursor's place from the terminal, so its first
/// output is a request for the cursor's position (`ESC[6n`), and on Windows 10 nothing the program writes comes out
/// until the page's terminal answers it.
pub struct PortablePtyHost;

impl PtyHost for PortablePtyHost {
    fn spawn(&self, request: &PtyRequest) -> Result<Box<dyn Pty>, PtyStage> {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: request.rows,
                cols: request.columns,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|_| PtyStage::Open)?;
        let mut command = CommandBuilder::new(&request.program);
        command.args(&request.args);
        command.cwd(&request.cwd);
        command.env_clear();
        for (name, value) in &request.env {
            command.env(name, value);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|_| PtyStage::Spawn)?;
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().map_err(|_| PtyStage::Open)?;
        let writer = pair.master.take_writer().map_err(|_| PtyStage::Open)?;
        Ok(Box::new(PortablePty {
            pid: child.process_id(),
            killer: Mutex::new(child.clone_killer()),
            child: Mutex::new(Some(child)),
            master: Mutex::new(Some(pair.master)),
            reader: Mutex::new(reader),
            writer: Mutex::new(writer),
            reaped: AtomicBool::new(false),
            #[cfg(unix)]
            hung_up: Mutex::new(Vec::new()),
        }))
    }
}

struct PortablePty {
    /// The supervisor's side of the PTY; on Windows taken away (so the pseudo console closes) by `close_console`.
    master: Mutex<Option<Box<dyn portable_pty::MasterPty + Send>>>,
    reader: Mutex<Box<dyn Read + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Option<Box<dyn portable_pty::Child + Send + Sync>>>,
    killer: Mutex<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
    pid: Option<u32>,
    /// Set once the program was waited for: its pid may belong to another process from then on.
    reaped: AtomicBool,
    /// The groups found at the hang-up, before the program got its signal: the kill reaches them even when the
    /// program was reaped in between (`groups` is empty then) and a child of its group outlived the hang-up.
    #[cfg(unix)]
    hung_up: Mutex<Vec<i32>>,
}

impl PortablePty {
    /// The process groups to signal: the program's own and the one in front, when it is another.
    #[cfg(unix)]
    fn groups(&self) -> Vec<i32> {
        if self.reaped.load(Ordering::SeqCst) {
            return Vec::new();
        }
        let mut groups: Vec<i32> = self
            .pid
            .and_then(|p| i32::try_from(p).ok())
            .into_iter()
            .collect();
        if let Some(front) = self.foreground().and_then(|p| i32::try_from(p).ok())
            && !groups.contains(&front)
        {
            groups.push(front);
        }
        groups
    }

    /// Closes the pseudo console: every program attached to it ends, and it writes what it has not painted yet before
    /// its output ends. On Windows 10 the close waits until that last output is read, so it runs on a thread of its
    /// own and the caller does not wait. The reader may be held at the gate meanwhile: an end gives every attachment
    /// its end first, which opens the gate, and once the session is done the reader reads on to the console's end
    /// (`read_to_close`).
    #[cfg(windows)]
    fn close_console(&self) {
        let Some(master) = lock(&self.master).take() else {
            return;
        };
        // When no thread can be started, the closure — and the master with it — is dropped here: closed all the same.
        let _ = std::thread::Builder::new()
            .name("devtabd-term-close".to_owned())
            .spawn(move || drop(master));
    }
}

impl Pty for PortablePty {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        match lock(&self.reader).read(buf) {
            // The program's side closed: Linux and macOS answer EIO once no process holds it.
            #[cfg(unix)]
            Err(e) if e.raw_os_error() == Some(libc::EIO) => Ok(0),
            other => other,
        }
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut writer = lock(&self.writer);
        writer.write_all(bytes)?;
        writer.flush()
    }

    fn resize(&self, columns: u16, rows: u16) -> io::Result<()> {
        lock(&self.master)
            .as_ref()
            .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?
            .resize(portable_pty::PtySize {
                rows,
                cols: columns,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(io::Error::other)
    }

    fn hang_up(&self) {
        // The program itself too: right after the start it may not have made its own group yet.
        // The groups first: once the program has its signal it may be reaped at once, and `groups` is empty then.
        #[cfg(unix)]
        let groups = self.groups();
        #[cfg(unix)]
        if !self.reaped.load(Ordering::SeqCst) {
            let _ = lock(&self.killer).kill();
        }
        #[cfg(unix)]
        for &group in &groups {
            crate::sys::hangup_group(group);
        }
        #[cfg(unix)]
        {
            *lock(&self.hung_up) = groups;
        }
        // Windows has no hang-up: the pseudo console closes, which ends the programs attached to it.
        #[cfg(windows)]
        self.close_console();
    }

    fn kill(&self) {
        #[cfg(unix)]
        if !self.reaped.load(Ordering::SeqCst)
            && let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok())
        {
            crate::sys::kill_process(pid);
        }
        #[cfg(unix)]
        {
            let mut groups = self.groups();
            for group in std::mem::take(&mut *lock(&self.hung_up)) {
                if !groups.contains(&group) {
                    groups.push(group);
                }
            }
            for group in groups {
                crate::sys::kill_group(group);
            }
        }
        // The killer holds the process's handle: its id cannot have gone to another process.
        #[cfg(windows)]
        {
            self.close_console();
            let _ = lock(&self.killer).kill();
        }
    }

    fn wait(&self) -> Option<i64> {
        let child = lock(&self.child).take();
        let status = child.and_then(|mut c| c.wait().ok());
        self.reaped.store(true, Ordering::SeqCst);
        // The program ended: its console's last output and then its end reach the reader.
        #[cfg(windows)]
        self.close_console();
        exit_code(&status?)
    }

    fn pid(&self) -> Option<u32> {
        self.pid
    }

    fn foreground(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            lock(&self.master)
                .as_ref()?
                .process_group_leader()
                .and_then(|p| u32::try_from(p).ok())
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    fn read_to_close(&self) -> bool {
        // Windows: to the console's end. Unix: until the program is waited for; a process that outlives it and
        // holds the terminal is not read for ever.
        cfg!(windows) || !self.reaped.load(Ordering::SeqCst)
    }
}

/// A stand-in for the tests (the module's own and the contract's): the test gives the program's output
/// ([`FakePty::push_output`]) and its end ([`FakePty::exit`]); input, sizes, hang-ups and kills are recorded, and
/// reads are counted. A hang-up ends the program (as SIGHUP does a shell) unless the test said it ignores it.
#[derive(Default)]
pub struct FakePtyHost {
    spawned: Mutex<Vec<Arc<FakePty>>>,
    fail: Mutex<Option<PtyStage>>,
    next_pid: Mutex<u32>,
}

impl FakePtyHost {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Makes the next spawn fail at `stage`.
    pub fn fail_next(&self, stage: PtyStage) {
        *lock(&self.fail) = Some(stage);
    }

    /// Every PTY started so far, in order.
    pub fn spawned(&self) -> Vec<Arc<FakePty>> {
        lock(&self.spawned).clone()
    }

    /// The PTY started last.
    pub fn last(&self) -> Option<Arc<FakePty>> {
        lock(&self.spawned).last().cloned()
    }
}

impl PtyHost for FakePtyHost {
    fn spawn(&self, request: &PtyRequest) -> Result<Box<dyn Pty>, PtyStage> {
        if let Some(stage) = lock(&self.fail).take() {
            return Err(stage);
        }
        let pid = {
            let mut next = lock(&self.next_pid);
            *next += 1;
            // Above every system's largest pid: no lookup of a fake pid finds a real process.
            10_000_000 + *next
        };
        let pty = Arc::new(FakePty {
            request: request.clone(),
            pid,
            state: Mutex::new(FakeState {
                foreground: Some(pid),
                ..FakeState::default()
            }),
            changed: Condvar::new(),
        });
        lock(&self.spawned).push(pty.clone());
        Ok(Box::new(FakeHandle(pty)))
    }
}

/// One PTY of [`FakePtyHost`].
pub struct FakePty {
    pub request: PtyRequest,
    pid: u32,
    state: Mutex<FakeState>,
    changed: Condvar,
}

#[derive(Default)]
struct FakeState {
    output: VecDeque<u8>,
    closed: bool,
    exited: bool,
    code: Option<i64>,
    input: Vec<u8>,
    sizes: Vec<(u16, u16)>,
    reads: u64,
    read_bytes: u64,
    hang_ups: u32,
    kills: u32,
    ignores_hang_up: bool,
    foreground: Option<u32>,
}

impl FakePty {
    /// Output of the program.
    pub fn push_output(&self, bytes: &[u8]) {
        lock(&self.state).output.extend(bytes);
        self.changed.notify_all();
    }

    /// The program ends with `code` (None: a signal): its side closes after what it wrote is read.
    pub fn exit(&self, code: Option<i64>) {
        let mut s = lock(&self.state);
        s.closed = true;
        if !s.exited {
            s.exited = true;
            s.code = code;
        }
        drop(s);
        self.changed.notify_all();
    }

    /// The program ignores SIGHUP: only a kill ends it.
    pub fn ignore_hang_up(&self) {
        lock(&self.state).ignores_hang_up = true;
    }

    /// What the terminal shows in front (the program's own pid at first).
    pub fn set_foreground(&self, pid: Option<u32>) {
        lock(&self.state).foreground = pid;
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn input(&self) -> Vec<u8> {
        lock(&self.state).input.clone()
    }

    pub fn sizes(&self) -> Vec<(u16, u16)> {
        lock(&self.state).sizes.clone()
    }

    pub fn reads(&self) -> u64 {
        lock(&self.state).reads
    }

    pub fn read_bytes(&self) -> u64 {
        lock(&self.state).read_bytes
    }

    /// Bytes pushed and not read yet.
    pub fn unread(&self) -> usize {
        lock(&self.state).output.len()
    }

    pub fn hang_ups(&self) -> u32 {
        lock(&self.state).hang_ups
    }

    pub fn kills(&self) -> u32 {
        lock(&self.state).kills
    }

    pub fn exited(&self) -> bool {
        lock(&self.state).exited
    }
}

struct FakeHandle(Arc<FakePty>);

impl Pty for FakeHandle {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let pty = &self.0;
        let mut s = lock(&pty.state);
        while s.output.is_empty() && !s.closed {
            s = pty.changed.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        let n = s.output.len().min(buf.len());
        let (front, back) = s.output.as_slices();
        let from_front = n.min(front.len());
        buf[..from_front].copy_from_slice(&front[..from_front]);
        buf[from_front..n].copy_from_slice(&back[..n - from_front]);
        s.output.drain(..n);
        s.reads += 1;
        s.read_bytes += n as u64;
        Ok(n)
    }

    fn write(&self, bytes: &[u8]) -> io::Result<()> {
        let mut s = lock(&self.0.state);
        if s.exited {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        s.input.extend_from_slice(bytes);
        Ok(())
    }

    fn resize(&self, columns: u16, rows: u16) -> io::Result<()> {
        lock(&self.0.state).sizes.push((columns, rows));
        Ok(())
    }

    fn hang_up(&self) {
        let ignores = {
            let mut s = lock(&self.0.state);
            s.hang_ups += 1;
            s.ignores_hang_up
        };
        if !ignores {
            self.0.exit(None);
        }
    }

    fn kill(&self) {
        lock(&self.0.state).kills += 1;
        self.0.exit(None);
    }

    fn wait(&self) -> Option<i64> {
        let pty = &self.0;
        let mut s = lock(&pty.state);
        loop {
            if s.exited {
                return s.code;
            }
            s = pty.changed.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn pid(&self) -> Option<u32> {
        Some(self.0.pid)
    }

    fn foreground(&self) -> Option<u32> {
        lock(&self.0.state).foreground
    }
}

#[cfg(test)]
mod tests {
    use super::exit_code;
    use portable_pty::ExitStatus;

    #[test]
    fn exit_codes_are_kept_whole() {
        assert_eq!(exit_code(&ExitStatus::with_exit_code(0)), Some(0));
        assert_eq!(exit_code(&ExitStatus::with_exit_code(4)), Some(4));
        assert_eq!(exit_code(&ExitStatus::with_exit_code(255)), Some(255));
        // Windows: an exit code above `i32::MAX` stays the system's number (a console's Ctrl+C, `0xC000013A`).
        assert_eq!(
            exit_code(&ExitStatus::with_exit_code(0xC000_013A)),
            Some(3_221_225_786)
        );
        assert_eq!(
            exit_code(&ExitStatus::with_exit_code(u32::MAX)),
            Some(4_294_967_295)
        );
        // A signal ended it: no code.
        assert_eq!(exit_code(&ExitStatus::with_signal("Killed")), None);
    }
}
