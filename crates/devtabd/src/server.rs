//! The server process (§2.6): verified against the pin, started with the D5 environment, handshake, empty trust
//! list; restarted with back-off (1, 2, 4 … 60 s) when it exits; projects reopened after a restart and once a day
//! when idle; stopped by closing its stdin.

use crate::clock::Clock;
use crate::journal::DebugLog;
use devtab_companion_api::methods::ServerRunState;
use devtab_server_client::handshake::{HandshakeError, handshake};
use devtab_server_client::pin::{Pin, PinError};
use devtab_server_client::spawn::{Running, ServerEnv, SpawnError, spawn};
use devtab_server_client::{Client, Command, ServerError, StreamItem, Window};
use serde_json::Value;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// How long a command may take.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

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
    /// Why the server is refused or restarting, in plain words.
    pub problem: Option<String>,
}

/// The pause before restart attempt `attempt` (0-based): 1, 2, 4 … 60 seconds.
pub fn backoff_ms(attempt: u32) -> u64 {
    1000u64.saturating_mul(1u64 << attempt.min(6)).min(60_000)
}

/// Whether a project open since `opened_ms` and idle since `active_ms` is due to be reopened (the server prunes
/// its history only when a project opens): once a day, and only after six idle hours.
pub fn reopen_due(opened_ms: u64, active_ms: u64, now_ms: u64) -> bool {
    const DAY: u64 = 24 * 3600 * 1000;
    const IDLE: u64 = 6 * 3600 * 1000;
    now_ms.saturating_sub(opened_ms) >= DAY && now_ms.saturating_sub(active_ms) >= IDLE
}

type EventFn = Arc<dyn Fn(Option<String>, Value) + Send + Sync>;
type ReadyFn = Box<dyn Fn(bool) + Send + Sync>;

/// The real server.
pub struct ServerManager {
    env: ServerEnv,
    pin: Pin,
    clock: Arc<dyn Clock>,
    log: Arc<DebugLog>,
    on_event: EventFn,
    /// Called after each successful start; `true` after a restart.
    on_ready: OnceLock<ReadyFn>,
    current: Mutex<Option<(Client, Child)>>,
    status: Mutex<ServerStatus>,
    stopping: AtomicBool,
}

impl ServerManager {
    pub fn new(
        env: ServerEnv,
        clock: Arc<dyn Clock>,
        log: Arc<DebugLog>,
        on_event: EventFn,
    ) -> Arc<Self> {
        Arc::new(Self {
            env,
            pin: Pin::pinned(),
            clock,
            log,
            on_event,
            on_ready: OnceLock::new(),
            current: Mutex::new(None),
            status: Mutex::new(ServerStatus {
                state: ServerRunState::Restarting,
                version: None,
                problem: None,
            }),
            stopping: AtomicBool::new(false),
        })
    }

    pub fn set_on_ready(&self, f: ReadyFn) {
        let _ = self.on_ready.set(f);
    }

    fn set_status(&self, state: ServerRunState, version: Option<String>, problem: Option<String>) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = ServerStatus {
            state,
            version,
            problem,
        };
    }

    /// Starts the server and the thread that restarts it.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        let _ = std::thread::Builder::new()
            .name("server-supervisor".into())
            .spawn(move || me.supervise());
    }

    fn supervise(self: Arc<Self>) {
        let mut attempt = 0u32;
        let mut restarted = false;
        while !self.stopping.load(Ordering::SeqCst) {
            let (closed_tx, closed_rx) = mpsc::channel::<()>();
            let started_at = self.clock.now_ms();
            match self.start_once(Box::new(move || {
                let _ = closed_tx.send(());
            })) {
                Ok(version) => {
                    self.log.info(&format!("server {version} ready"));
                    self.set_status(ServerRunState::Running, Some(version), None);
                    if let Some(ready) = self.on_ready.get() {
                        ready(restarted);
                    }
                    let _ = closed_rx.recv();
                    if self.stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    self.reap();
                    self.log.warn("server exited; restarting");
                    // A server that ran for a while starts the back-off again.
                    if self.clock.now_ms().saturating_sub(started_at) > 600_000 {
                        attempt = 0;
                    }
                }
                Err(Start::Refused(reason)) => {
                    self.log.warn(&format!("server refused: {reason}"));
                    self.set_status(ServerRunState::Refused, None, Some(reason));
                    self.reap();
                    return;
                }
                Err(Start::Failed(reason)) => {
                    self.log.warn(&format!("server did not start: {reason}"));
                    self.reap();
                }
            }
            self.set_status(
                ServerRunState::Restarting,
                None,
                Some("the server is restarting".into()),
            );
            self.clock.sleep_ms(backoff_ms(attempt));
            attempt = attempt.saturating_add(1);
            restarted = true;
        }
    }

    fn start_once(&self, on_close: Box<dyn FnOnce() + Send>) -> Result<String, Start> {
        let on_event = self.on_event.clone();
        let Running { child, client } = spawn(
            &self.env,
            &self.pin,
            Box::new(move |w, e| on_event(w, e)),
            on_close,
        )
        .map_err(|e| match e {
            SpawnError::Pin(PinError::Mismatch { .. }) => Start::Refused(
                "the server binary does not match its pin (pins/openidea-server.toml)".into(),
            ),
            SpawnError::Pin(PinError::Unreadable(_)) => {
                Start::Refused("the server binary is missing or unreadable".into())
            }
            SpawnError::Pin(e @ PinError::NoTarget(_)) => Start::Refused(e.to_string()),
            SpawnError::Io(e) => Start::Failed(e.to_string()),
        })?;
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((client.clone(), child));
        handshake(&client, &self.pin).map_err(|e| match e {
            HandshakeError::Server(e) => Start::Failed(e.to_string()),
            other => Start::Refused(other.to_string()),
        })
    }

    fn reap(&self) {
        if let Some((client, mut child)) = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            client.close_input();
            wait_or_kill(&mut child, Duration::from_secs(10));
        }
    }

    fn client(&self) -> Result<Client, ServerError> {
        let status = self.status();
        if status.state != ServerRunState::Running {
            return Err(ServerError::Closed);
        }
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|(c, _)| c.clone())
            .ok_or(ServerError::Closed)
    }
}

enum Start {
    /// Never retried: the binary or the server breaks the pin or an invariant.
    Refused(String),
    /// Retried with back-off.
    Failed(String),
}

fn wait_or_kill(child: &mut Child, limit: Duration) {
    let deadline = std::time::Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

impl ServerApi for ServerManager {
    fn invoke(&self, window: &Window, command: &Command) -> Result<Value, ServerError> {
        self.client()?.invoke(window, command, COMMAND_TIMEOUT)
    }

    fn invoke_stream(
        &self,
        window: &Window,
        command: &Command,
    ) -> Result<Receiver<StreamItem>, ServerError> {
        self.client()?.invoke_stream(window, command)
    }

    fn status(&self) -> ServerStatus {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Closes the server's stdin (its normal stop) and waits up to 10 s, then kills it.
    fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.reap();
    }

    fn trust_empty(&self) -> Option<bool> {
        let client = self.client().ok()?;
        Some(devtab_server_client::handshake::check_trust_empty(&client).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_a_minute() {
        let pauses: Vec<u64> = (0..9).map(backoff_ms).collect();
        assert_eq!(
            pauses,
            [1000, 2000, 4000, 8000, 16000, 32000, 60000, 60000, 60000]
        );
    }

    #[test]
    fn reopening_waits_for_a_day_and_six_idle_hours() {
        let h = 3600 * 1000;
        assert!(!reopen_due(0, 0, 23 * h));
        assert!(reopen_due(0, 0, 24 * h));
        assert!(!reopen_due(0, 20 * h, 25 * h));
        assert!(reopen_due(0, 20 * h, 26 * h));
    }
}
