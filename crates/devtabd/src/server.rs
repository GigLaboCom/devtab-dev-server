//! The server (§2.6, D51): the `OpenIDEA` server runs inside this process (`devtab_server`), on a thread and a runtime
//! of its own, behind an in-memory channel; the client, the handshake and the check of its empty trust list are those
//! of a server process. Its library keeps state for the whole process, so the server is never restarted in place:
//! when it fails — its thread panics or its loop ends by itself, or after a command that took longer than
//! [`COMMAND_TIMEOUT`] it does not answer within [`ANSWER_LIMIT`] — the failure is reported once
//! ([`ServerManager::set_on_failure`]) and `devtabd` ends with [`EXIT_SERVER_FAILED`], to be started again by
//! launchd or the relay. Projects are reopened once a day when idle; the server is stopped by closing its input.

use crate::clock::Clock;
use devtab_companion_api::methods::ServerRunState;
use devtab_server_client::handshake::{HandshakeError, handshake};
use devtab_server_client::pin::Pin;
use devtab_server_client::rpc::Protocol;
use devtab_server_client::setup::{NewLineEnds, ServerKeep};
use devtab_server_client::{Client, Command, ServerError, StreamItem, Window};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

/// How long a command may take.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the server has to answer a request for its list of commands after a command took longer than
/// [`COMMAND_TIMEOUT`]; a server that does not has stopped answering for good.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(15);

/// How long a stop waits for the server to end after its input closed (it gives its language servers 10 s).
const STOP_LIMIT: Duration = Duration::from_secs(15);

/// The exit code of `devtabd` after its server failed: launchd (which starts the agent again when it does not exit
/// with 0) or the relay start it again, with a clean server.
pub const EXIT_SERVER_FAILED: u8 = 70;

/// What the supervisor needs of a server: the real one or a fake in tests.
pub trait ServerApi: Send + Sync {
    fn invoke(&self, window: &Window, command: &Command) -> Result<Value, ServerError>;
    fn invoke_stream(
        &self,
        window: &Window,
        command: &Command,
    ) -> Result<Receiver<StreamItem>, ServerError>;
    fn status(&self) -> ServerStatus;
    /// Asks the server for its trust list again: `Some(true)` when it is empty (for `devtab doctor`).
    fn trust_empty(&self) -> Option<bool> {
        None
    }
    /// Stops the server for good (the supervisor is stopping).
    fn stop(&self) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatus {
    pub state: ServerRunState,
    pub version: Option<String>,
    /// Why the server is refused or not running, in plain words.
    pub problem: Option<String>,
}

/// Whether a project open since `opened_ms` and idle since `active_ms` is due to be reopened (the server prunes
/// its history only when a project opens): once a day, and only after six idle hours.
pub fn reopen_due(opened_ms: u64, active_ms: u64, now_ms: u64) -> bool {
    const DAY: u64 = 24 * 3600 * 1000;
    const IDLE: u64 = 6 * 3600 * 1000;
    now_ms.saturating_sub(opened_ms) >= DAY && now_ms.saturating_sub(active_ms) >= IDLE
}

/// Why the server failed. Never carries a path or a message of the server: the debug log takes the reason only (the
/// message of a panic goes to `devtabd`'s stderr, as Rust prints it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// It did not complete its start: no channel, or no answer in the handshake.
    Start,
    /// Code of the server panicked on its thread.
    Panicked,
    /// Its loop ended by itself, with this code.
    Ended(i32),
    /// A command took longer than [`COMMAND_TIMEOUT`], and then it did not answer within [`ANSWER_LIMIT`].
    Unresponsive,
}

impl Failure {
    /// The reason in plain words.
    pub fn reason(self) -> String {
        match self {
            Failure::Start => "the server did not start".to_owned(),
            Failure::Panicked => "the server's thread panicked".to_owned(),
            Failure::Ended(code) => format!("the server ended by itself (code {code})"),
            Failure::Unresponsive => "the server stopped answering".to_owned(),
        }
    }

    /// A short code for the journal.
    pub fn code(self) -> &'static str {
        match self {
            Failure::Start => "server-start-failed",
            Failure::Panicked => "server-panicked",
            Failure::Ended(_) => "server-ended",
            Failure::Unresponsive => "server-unresponsive",
        }
    }
}

/// How the supervisor reaches a server: what it writes, its input, and how to make it end when it does not end by
/// itself after its input closed (nothing to do for the server inside this process).
pub struct Transport {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub kill: KillFn,
}

/// Called once when the server ended, with why (its end after a stop is not a failure).
pub type OnEnd = Box<dyn FnOnce(Failure) + Send>;

/// Starts a server and returns how to reach it: the server inside this process ([`in_process`]), or in the tests a
/// server process of their own.
pub type Starter = Box<dyn Fn(OnEnd) -> std::io::Result<Transport> + Send + Sync>;

/// The server inside this process, in the state folder `server_home` (its settings written first, new files with
/// `line_ends`: `[server] line_separator` when `devtabd` started; the history's term and size of all projects,
/// `keep`, until the supervisor writes a project's own before it opens the project). Once per process: a second start
/// is refused. `clock` times the panic a debug build's test asks for (`DEVTAB_TEST_PANIC_MS`).
pub fn in_process(
    server_home: PathBuf,
    line_ends: NewLineEnds,
    keep: ServerKeep,
    clock: Arc<dyn Clock>,
) -> Starter {
    static STARTED: AtomicBool = AtomicBool::new(false);
    Box::new(move |on_end: OnEnd| {
        if STARTED.swap(true, Ordering::SeqCst) {
            return Err(std::io::Error::other(
                "the server was started in this process already",
            ));
        }
        devtab_server_client::setup::prepare_home(&server_home, line_ends, keep)?;
        let on_end: Box<dyn FnOnce(devtab_server::Ended) + Send> = Box::new(move |ended| {
            on_end(match ended {
                devtab_server::Ended::Returned(code) => Failure::Ended(code),
                devtab_server::Ended::Panicked(_) => Failure::Panicked,
            });
        });
        let channel = match test_panic_after() {
            Some(after) => {
                let (ask, asked) = std::sync::mpsc::channel();
                let clock = clock.clone();
                std::thread::Builder::new()
                    .name("server-test-panic".into())
                    .spawn(move || {
                        clock.sleep_ms(after);
                        let _ = ask.send(());
                    })?;
                devtab_server::start_panicking_when(server_home.clone(), asked, on_end)?
            }
            None => devtab_server::start(server_home.clone(), on_end)?,
        };
        Ok(Transport {
            reader: Box::new(channel.reader),
            writer: Box::new(channel.writer),
            kill: Box::new(|| {}),
        })
    })
}

/// A debug build's server panics on its thread this many milliseconds of the supervisor's clock after it started
/// when `DEVTAB_TEST_PANIC_MS` was in `devtabd`'s environment: for the tests of a failed server (with
/// `DEVTAB_TEST_CLOCK`, when the test moves the time).
fn test_panic_after() -> Option<u64> {
    if !cfg!(debug_assertions) {
        return None;
    }
    crate::env::inherited::var("DEVTAB_TEST_PANIC_MS")?
        .parse()
        .ok()
}

type EventFn = Arc<dyn Fn(Option<String>, Value) + Send + Sync>;
type ReadyFn = Box<dyn Fn() + Send + Sync>;
type FailureFn = Box<dyn Fn(Failure) + Send + Sync>;
type KillFn = Box<dyn Fn() + Send + Sync>;

/// The real server.
pub struct ServerManager {
    me: Weak<Self>,
    starter: Starter,
    on_event: EventFn,
    /// Called once the server answered its handshake.
    on_ready: OnceLock<ReadyFn>,
    /// Called once when the server failed (`devtabd` ends there).
    on_failure: OnceLock<FailureFn>,
    current: Mutex<Option<(Client, KillFn)>>,
    status: Mutex<ServerStatus>,
    stopping: AtomicBool,
    failed: AtomicBool,
    /// Whether the server ended, for a stop to wait on.
    ended: (Mutex<bool>, Condvar),
    watching: AtomicBool,
    limits: Mutex<(Duration, Duration)>,
}

impl ServerManager {
    pub fn new(starter: Starter, on_event: EventFn) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            starter,
            on_event,
            on_ready: OnceLock::new(),
            on_failure: OnceLock::new(),
            current: Mutex::new(None),
            status: Mutex::new(ServerStatus {
                state: ServerRunState::Restarting,
                version: None,
                problem: None,
            }),
            stopping: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            ended: (Mutex::new(false), Condvar::new()),
            watching: AtomicBool::new(false),
            limits: Mutex::new((COMMAND_TIMEOUT, ANSWER_LIMIT)),
        })
    }

    pub fn set_on_ready(&self, f: ReadyFn) {
        let _ = self.on_ready.set(f);
    }

    pub fn set_on_failure(&self, f: FailureFn) {
        let _ = self.on_failure.set(f);
    }

    /// Other limits than [`COMMAND_TIMEOUT`] and [`ANSWER_LIMIT`] (the tests of a server that hangs).
    pub fn set_limits(&self, command: Duration, answer: Duration) {
        *lock(&self.limits) = (command, answer);
    }

    /// Whether the check after a command that timed out still waits for the server's answer: a test waits for it to
    /// end before it says that nothing failed.
    pub fn watching(&self) -> bool {
        self.watching.load(Ordering::SeqCst)
    }

    fn set_status(&self, state: ServerRunState, version: Option<String>, problem: Option<String>) {
        *lock(&self.status) = ServerStatus {
            state,
            version,
            problem,
        };
    }

    /// Does not start the server: it stays `refused`, with `reason` in plain words (`devtab status`, `devtab
    /// doctor`). For what `devtabd` finds wrong before the start (`crate::server_git`).
    pub fn refuse(&self, reason: String) {
        tracing::warn!("server refused: {reason}");
        self.set_status(ServerRunState::Refused, None, Some(reason));
    }

    /// Starts the server on a thread of the supervisor's.
    pub fn start(self: &Arc<Self>) {
        self.start_after(|| {});
    }

    /// Starts the server on a thread of the supervisor's once `pause` returned (the pause after earlier failures,
    /// `restarts`): until then the server is `restarting`, as while it starts.
    pub fn start_after(self: &Arc<Self>, pause: impl FnOnce() + Send + 'static) {
        let me = self.clone();
        let _ = std::thread::Builder::new()
            .name("server-start".into())
            .spawn(move || {
                pause();
                me.start_now();
            });
    }

    fn start_now(self: &Arc<Self>) {
        match self.start_once() {
            Ok(version) => {
                tracing::info!("server {version} ready inside devtabd");
                self.set_status(ServerRunState::Running, Some(version), None);
                if let Some(ready) = self.on_ready.get() {
                    ready();
                }
            }
            Err(Start::Refused(reason)) => {
                tracing::warn!("server refused: {reason}");
                self.set_status(ServerRunState::Refused, None, Some(reason));
            }
            Err(Start::Failed) => self.fail(Failure::Start),
        }
    }

    fn start_once(self: &Arc<Self>) -> Result<String, Start> {
        let weak: Weak<Self> = Arc::downgrade(self);
        let Transport {
            reader,
            writer,
            kill,
        } = (self.starter)(Box::new(move |failure| {
            if let Some(me) = weak.upgrade() {
                me.ended(failure);
            }
        }))
        .map_err(|e| {
            tracing::warn!("the server could not be started: {e}");
            Start::Failed
        })?;
        let on_event = self.on_event.clone();
        let client = Client::start(
            reader,
            writer,
            Box::new(move |w, e| on_event(w, e)),
            Box::new(|| {}),
        );
        *lock(&self.current) = Some((client.clone(), kill));
        handshake(&client, &Pin::pinned()).map_err(|e| match e {
            HandshakeError::Server(_) => Start::Failed,
            other => Start::Refused(other.to_string()),
        })
    }

    /// The server ended: after a stop that is expected; otherwise it failed.
    fn ended(&self, failure: Failure) {
        {
            let (done, cv) = &self.ended;
            *lock(done) = true;
            cv.notify_all();
        }
        if !self.stopping.load(Ordering::SeqCst) {
            self.fail(failure);
        }
    }

    /// Reports a failure once: the status says so (calls are refused as while the server starts), the debug log
    /// gives the reason, and the supervisor is told.
    fn fail(&self, failure: Failure) {
        if self.failed.swap(true, Ordering::SeqCst) {
            return;
        }
        tracing::warn!("{}", failure.reason());
        self.set_status(
            ServerRunState::Restarting,
            None,
            Some(format!("{}; the companion restarts", failure.reason())),
        );
        if let Some(on_failure) = self.on_failure.get() {
            on_failure(failure);
        }
    }

    /// After a command timed out: asks the server for its commands on a thread of its own (the caller has its answer
    /// already); no answer within the limit is a failure.
    fn watch(&self, client: Client) {
        let Some(me) = self.me.upgrade() else { return };
        if self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let answer = lock(&self.limits).1;
        let spawned = std::thread::Builder::new()
            .name("server-watch".into())
            .spawn(move || {
                let reply = client.request(Protocol::Commands, &json!({}), answer);
                me.watching.store(false, Ordering::SeqCst);
                if reply == Err(ServerError::Timeout) {
                    me.fail(Failure::Unresponsive);
                }
            });
        if spawned.is_err() {
            self.watching.store(false, Ordering::SeqCst);
        }
    }

    fn client(&self) -> Result<Client, ServerError> {
        let status = ServerApi::status(self);
        if status.state != ServerRunState::Running {
            return Err(ServerError::Closed);
        }
        lock(&self.current)
            .as_ref()
            .map(|(c, _)| c.clone())
            .ok_or(ServerError::Closed)
    }
}

enum Start {
    /// The server breaks an invariant of the handshake (version, commands, trust list): it is not used.
    Refused(String),
    /// It did not start or did not answer.
    Failed,
}

impl ServerApi for ServerManager {
    /// One command; a command that takes longer than the limit is answered [`ServerError::Timeout`], as before, and
    /// makes the manager check that the server still answers at all.
    fn invoke(&self, window: &Window, command: &Command) -> Result<Value, ServerError> {
        let client = self.client()?;
        let limit = lock(&self.limits).0;
        let reply = client.invoke(window, command, limit);
        if reply == Err(ServerError::Timeout) {
            self.watch(client);
        }
        reply
    }

    fn invoke_stream(
        &self,
        window: &Window,
        command: &Command,
    ) -> Result<Receiver<StreamItem>, ServerError> {
        self.client()?.invoke_stream(window, command)
    }

    fn status(&self) -> ServerStatus {
        lock(&self.status).clone()
    }

    /// Closes the server's input (its normal stop) and waits up to [`STOP_LIMIT`] for it to end.
    fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let Some((client, kill)) = lock(&self.current).take() else {
            return;
        };
        client.close_input();
        let (done, cv) = &self.ended;
        let (guard, waited) = cv
            .wait_timeout_while(lock(done), STOP_LIMIT, |ended| !*ended)
            .unwrap_or_else(PoisonError::into_inner);
        drop(guard);
        if waited.timed_out() {
            tracing::warn!("the server did not end in time after its input closed");
            kill();
        }
    }

    fn trust_empty(&self) -> Option<bool> {
        let client = self.client().ok()?;
        Some(devtab_server_client::handshake::check_trust_empty(&client).is_ok())
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtab_server_client::rpc::{read_message, write_message};
    use std::io::BufReader;
    use std::sync::mpsc;

    #[test]
    fn reopening_waits_for_a_day_and_six_idle_hours() {
        let h = 3600 * 1000;
        assert!(!reopen_due(0, 0, 23 * h));
        assert!(reopen_due(0, 0, 24 * h));
        assert!(!reopen_due(0, 20 * h, 25 * h));
        assert!(reopen_due(0, 20 * h, 26 * h));
    }

    /// What the stand-in server does with a command (the handshake it always answers).
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Then {
        /// Commands are never answered; requests for the list of commands are.
        HangOnCommands,
        /// Nothing is answered after the handshake.
        HangOnEverything,
    }

    /// A stand-in server on a thread, over pipes: it answers the handshake, then behaves as `then`; when its input
    /// ends it tells `on_end` it returned 0. `ended` lets a test end it as if it panicked.
    fn stand_in(then: Then, ended: Arc<Mutex<Option<OnEnd>>>) -> Starter {
        Box::new(move |on_end: OnEnd| {
            let (from_server, to_client) = std::io::pipe()?;
            let (from_client, to_server) = std::io::pipe()?;
            *ended.lock().unwrap() = Some(on_end);
            let ended = ended.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(from_client);
                let mut out = to_client;
                let mut handshaken = false;
                while let Ok(Some(body)) = read_message(&mut reader) {
                    let m: Value = serde_json::from_slice(&body).unwrap();
                    let id = m["id"].clone();
                    let method = m["method"].as_str().unwrap_or_default();
                    let cmd = m["params"]["cmd"].as_str().unwrap_or_default();
                    let result = match (method, cmd) {
                        ("initialize", _) => json!({"version": "0.1.44", "protocol": 2}),
                        ("commands", _) if !handshaken || then == Then::HangOnCommands => {
                            json!(Command::ALL)
                        }
                        ("invoke", "project_trust_list") if !handshaken => {
                            handshaken = true;
                            json!({"locations": [], "projects": []})
                        }
                        _ => continue,
                    };
                    let _ = write_message(
                        &mut out,
                        &json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    );
                }
                if let Some(on_end) = ended.lock().unwrap().take() {
                    on_end(Failure::Ended(0));
                }
            });
            Ok(Transport {
                reader: Box::new(from_server),
                writer: Box::new(to_server),
                kill: Box::new(|| {}),
            })
        })
    }

    fn manager(
        then: Then,
    ) -> (
        Arc<ServerManager>,
        Arc<Mutex<Option<OnEnd>>>,
        Receiver<Failure>,
    ) {
        let ended = Arc::new(Mutex::new(None));
        let manager = ServerManager::new(stand_in(then, ended.clone()), Arc::new(|_, _| {}));
        // A command the stand-in never answers times out at once; the check after it waits as long as a test
        // allows for an answer that comes (a server that answers nothing is given a short one by its test).
        manager.set_limits(Duration::from_millis(200), PATIENCE);
        let (tx, failures) = mpsc::channel();
        let tx = Mutex::new(tx);
        manager.set_on_failure(Box::new(move |f| {
            let _ = tx.lock().unwrap().send(f);
        }));
        manager.start();
        wait_until(|| manager.status().state == ServerRunState::Running);
        (manager, ended, failures)
    }

    /// A guard against a hang only, never a measure of speed.
    const PATIENCE: Duration = Duration::from_secs(120);

    fn wait_until(ok: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + PATIENCE;
        while !ok() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_server_started_after_a_pause_is_restarting_until_the_pause_ends() {
        let ended = Arc::new(Mutex::new(None));
        let manager =
            ServerManager::new(stand_in(Then::HangOnCommands, ended), Arc::new(|_, _| {}));
        let (release, pause) = mpsc::channel::<()>();
        let (in_pause, pausing) = mpsc::channel::<()>();
        manager.start_after(move || {
            let _ = in_pause.send(());
            let _ = pause.recv();
        });
        // Inside the pause, however long the thread took to get there.
        pausing.recv().unwrap();
        assert_eq!(manager.status().state, ServerRunState::Restarting);
        let w = Window::for_project("p_abcdefgh23").unwrap();
        assert_eq!(manager.invoke(&w, &a_command()), Err(ServerError::Closed));
        release.send(()).unwrap();
        wait_until(|| manager.status().state == ServerRunState::Running);
        manager.stop();
    }

    fn a_command() -> Command {
        Command::VcsStatus
    }

    #[test]
    fn a_command_over_the_limit_is_refused_as_before_and_a_server_that_still_answers_goes_on() {
        let (manager, _ended, failures) = manager(Then::HangOnCommands);
        let w = Window::for_project("p_abcdefgh23").unwrap();
        assert_eq!(manager.invoke(&w, &a_command()), Err(ServerError::Timeout));
        // The check that followed got its answer: nothing failed.
        wait_until(|| !manager.watching());
        assert!(failures.try_recv().is_err());
        assert_eq!(manager.status().state, ServerRunState::Running);
        manager.stop();
    }

    #[test]
    fn a_server_that_stops_answering_fails_once() {
        let (manager, _ended, failures) = manager(Then::HangOnEverything);
        // Nothing will answer the check: it may give up at once.
        manager.set_limits(Duration::from_millis(200), Duration::from_millis(200));
        let w = Window::for_project("p_abcdefgh23").unwrap();
        assert_eq!(manager.invoke(&w, &a_command()), Err(ServerError::Timeout));
        assert_eq!(failures.recv_timeout(PATIENCE), Ok(Failure::Unresponsive));
        // Refused before it reaches the server, so no second check, no second failure.
        assert_eq!(manager.invoke(&w, &a_command()), Err(ServerError::Closed));
        assert!(!manager.watching());
        assert!(failures.try_recv().is_err(), "once");
        let status = manager.status();
        assert_eq!(status.state, ServerRunState::Restarting);
        assert_eq!(
            status.problem.as_deref(),
            Some("the server stopped answering; the companion restarts")
        );
    }

    #[test]
    fn the_end_of_the_server_is_a_failure_but_not_after_a_stop() {
        let (_first, ended, failures) = manager(Then::HangOnCommands);
        let on_end = ended.lock().unwrap().take().unwrap();
        on_end(Failure::Panicked);
        assert_eq!(failures.try_recv(), Ok(Failure::Panicked));
        let (manager, ended, failures) = self::manager(Then::HangOnCommands);
        manager.stop();
        // Once the stand-in told its end: not a failure.
        wait_until(|| ended.lock().unwrap().is_none());
        assert!(failures.try_recv().is_err());
        drop(manager);
        assert_eq!(Failure::Panicked.code(), "server-panicked");
        assert_eq!(
            Failure::Ended(1).reason(),
            "the server ended by itself (code 1)"
        );
    }
}
