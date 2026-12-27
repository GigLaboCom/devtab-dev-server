//! A browser connection's outgoing side and the event hub. Frames are serialised, chunked (§4.3) and queued for
//! the connection's writer thread, so a slow page never blocks the server's reader.

use crate::peer;
use devtab_companion_api::chunk::split;
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::profile::PageBrowser;
use devtab_server_client::Window;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

/// A cancellable call in progress.
pub struct Cancel {
    pub flag: Arc<AtomicBool>,
    /// The server's request id and window, to cancel the command there too.
    pub server: Option<(u64, Window)>,
}

pub struct Conn {
    pub id: u64,
    tx: SyncSender<Vec<u8>>,
    max_frame: usize,
    pub greeted: AtomicBool,
    pub subscriptions: Mutex<HashSet<String>>,
    pub searches: AtomicUsize,
    pub cancels: Mutex<HashMap<u64, Cancel>>,
    /// A frame came already (the relay's origin is taken only as the first one).
    pub started: AtomicBool,
    /// The extension's origin, as the relay checked it.
    origin: OnceLock<String>,
    /// The page's install number, from a page of an origin the relay named, and the name of `hello.profile` with its
    /// time: which browser profile this connection is (`crate::profiles`).
    install: OnceLock<(String, Option<(String, u64)>)>,
    /// The browser the page runs in: its own word (`profile.setBrowser`), or what its origin tells.
    browser: Mutex<Option<PageBrowser>>,
    /// The page's `hello` made its profile, so no person has seen the name the companion gave it.
    pub made_profile: AtomicBool,
    /// What the page last said with `page.activity`.
    pub activity: Mutex<Option<Activity>>,
    /// Whether the relay on the other end of `browser.sock` is sandboxed, as `peer::check` found it (`None`: the
    /// system cannot tell).
    pub peer_sandboxed: Option<bool>,
    /// The process id of that relay, which the page's browser started (0: not known, a connection of tests).
    pub relay: i32,
    /// When the opening this connection claimed last was made, until `page.bringForward` uses it up.
    pub forward: Mutex<Option<u64>>,
    /// The data of the last event of each name told by [`EventHub::broadcast_changed`].
    told: Mutex<HashMap<String, Value>>,
    /// The terminal's attachments of this connection and its last `terminal.lease` (`crate::terminal::lease`).
    pub leases: Mutex<crate::terminal::lease::Leases>,
    /// Frames queued and not written to the socket yet (the writer thread counts them down).
    unwritten: Arc<AtomicUsize>,
}

/// A page's `page.activity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    pub visible: bool,
    /// When it last got the focus (never later than when it said so).
    pub focused_at: u64,
    /// When it said so.
    pub reported_ms: u64,
    /// It claims scratches too (`opens` named `scratch`).
    pub scratch: bool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn frame_id(frame: &ServerFrame) -> Option<u64> {
    match frame {
        ServerFrame::Result { id, .. } | ServerFrame::Stream { id, .. } => Some(*id),
        ServerFrame::Error { id, .. } => *id,
        _ => None,
    }
}

impl Conn {
    pub fn new(
        id: u64,
        tx: SyncSender<Vec<u8>>,
        max_frame: usize,
        peer_sandboxed: Option<bool>,
    ) -> Self {
        Self {
            id,
            tx,
            max_frame,
            greeted: AtomicBool::new(false),
            subscriptions: Mutex::new(HashSet::new()),
            searches: AtomicUsize::new(0),
            cancels: Mutex::new(HashMap::new()),
            started: AtomicBool::new(false),
            origin: OnceLock::new(),
            install: OnceLock::new(),
            browser: Mutex::new(None),
            made_profile: AtomicBool::new(false),
            activity: Mutex::new(None),
            peer_sandboxed,
            relay: 0,
            forward: Mutex::new(None),
            told: Mutex::new(HashMap::new()),
            leases: Mutex::new(crate::terminal::lease::Leases::default()),
            unwritten: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// The same connection, of the relay with this process id.
    #[must_use]
    pub fn of_relay(self, relay: i32) -> Self {
        Self { relay, ..self }
    }

    /// The count of frames queued and not written yet, for the writer thread to count down.
    pub fn unwritten(&self) -> Arc<AtomicUsize> {
        self.unwritten.clone()
    }

    /// A connection of tests whose peer the system judged as `peer_sandboxed`, and the receiver of its frames.
    pub fn for_test_with_peer(peer_sandboxed: Option<bool>) -> (Self, Receiver<Vec<u8>>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(1024);
        (Self::new(1, tx, 900 * 1024, peer_sandboxed), rx)
    }

    /// Whether this connection's peer may use the terminal (`peer::terminal_allowed`).
    pub fn terminal_peer_known(&self) -> bool {
        peer::terminal_allowed(self.peer_sandboxed)
    }

    /// The extension's origin, if the relay told it.
    pub fn origin(&self) -> Option<String> {
        self.origin.get().cloned()
    }

    /// Notes the origin the relay told (once).
    pub fn set_origin(&self, origin: String) {
        let _ = self.origin.set(origin);
    }

    /// The page's install number, if it named one.
    pub fn install(&self) -> Option<&str> {
        self.install.get().map(|(install, _)| install.as_str())
    }

    /// The name of the profile the page said in `hello`, with its time.
    pub fn hello_name(&self) -> Option<&(String, u64)> {
        self.install.get().and_then(|(_, name)| name.as_ref())
    }

    /// Notes the page's install number and the name it said with it (once).
    pub fn set_install(&self, install: String, name: Option<(String, u64)>) {
        let _ = self.install.set((install, name));
    }

    pub fn browser(&self) -> Option<PageBrowser> {
        *lock(&self.browser)
    }

    pub fn set_browser(&self, browser: PageBrowser) {
        *lock(&self.browser) = Some(browser);
    }

    fn pieces(&self, frame: &ServerFrame) -> Vec<String> {
        let json = serde_json::to_string(frame).unwrap_or_default();
        split(&json, frame_id(frame), self.max_frame)
    }

    /// Queues a frame (waits if the queue is full). False once the connection is gone.
    pub fn send(&self, frame: &ServerFrame) -> bool {
        self.pieces(frame).into_iter().all(|p| {
            let sent = self.tx.send(p.into_bytes()).is_ok();
            if sent {
                self.unwritten.fetch_add(1, Ordering::SeqCst);
            }
            sent
        })
    }

    /// Queues an event without waiting; a full queue drops it (the page reads again on the next event).
    pub fn send_event(&self, frame: &ServerFrame) -> bool {
        self.pieces(frame)
            .into_iter()
            .all(|p| match self.tx.try_send(p.into_bytes()) {
                Ok(()) => {
                    self.unwritten.fetch_add(1, Ordering::SeqCst);
                    true
                }
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
            })
    }

    /// The connection closed: every call it still runs is told to stop (a stream of `terminal.attach` takes its
    /// attachment away); the server's requests among them, to cancel there too.
    pub fn stop_calls(&self) -> Vec<(u64, Window)> {
        let calls: Vec<Cancel> = lock(&self.cancels).drain().map(|(_, c)| c).collect();
        calls
            .into_iter()
            .filter_map(|cancel| {
                cancel.flag.store(true, Ordering::SeqCst);
                cancel.server
            })
            .collect()
    }

    /// Whether the page said it claims scratches (`page.activity.opens`).
    pub fn claims_scratches(&self) -> bool {
        lock(&self.activity).is_some_and(|a| a.scratch)
    }

    pub fn subscribed(&self, project: &str) -> bool {
        lock(&self.subscriptions).contains(project)
    }
}

/// Every live browser connection, for events.
#[derive(Default)]
pub struct EventHub {
    conns: Mutex<Vec<Weak<Conn>>>,
}

impl EventHub {
    pub fn register(&self, conn: &Arc<Conn>) {
        let mut conns = lock(&self.conns);
        conns.retain(|c| c.strong_count() > 0);
        conns.push(Arc::downgrade(conn));
    }

    /// How many connections the relay named as `origin`'s and that said hello.
    pub fn count_of(&self, origin: &str) -> usize {
        self.live()
            .iter()
            .filter(|c| {
                c.greeted.load(Ordering::SeqCst) && c.origin.get().is_some_and(|o| o == origin)
            })
            .count()
    }

    fn live(&self) -> Vec<Arc<Conn>> {
        lock(&self.conns).iter().filter_map(Weak::upgrade).collect()
    }

    /// Waits up to `limit` (the real time: the supervisor is about to leave) until every connection's queued frames
    /// are written to its socket; whether they are.
    pub fn written_within(&self, limit: std::time::Duration) -> bool {
        let started = std::time::Instant::now();
        loop {
            if self
                .live()
                .iter()
                .all(|c| c.unwritten.load(Ordering::SeqCst) == 0)
            {
                return true;
            }
            if started.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// An event about a project, to the connections subscribed to it.
    pub fn publish(&self, project: &str, name: &str, data: Value) {
        let frame = ServerFrame::Event {
            name: name.to_owned(),
            project: Some(project.to_owned()),
            data,
        };
        for conn in self.live().into_iter().filter(|c| c.subscribed(project)) {
            conn.send_event(&frame);
        }
    }

    /// An event about the companion, to every connection that finished the handshake.
    pub fn broadcast(&self, name: &str, data: Value) {
        self.broadcast_to(name, data, |_| true);
    }

    /// An event about the companion, to the connections past the handshake that `to` chooses.
    pub fn broadcast_to(&self, name: &str, data: Value, to: impl Fn(&Conn) -> bool) {
        let frame = ServerFrame::Event {
            name: name.to_owned(),
            project: None,
            data,
        };
        for conn in self
            .live()
            .into_iter()
            .filter(|c| c.greeted.load(Ordering::SeqCst) && to(c))
        {
            conn.send_event(&frame);
        }
    }

    /// An event about the companion whose data depends on the connection (`data`), to every connection that finished
    /// the handshake and was not told the same data last time.
    pub fn broadcast_changed(&self, name: &str, data: impl Fn(&Conn) -> Value) {
        self.broadcast_changed_with(false, name, data);
    }

    /// [`Self::broadcast_changed`]; `again`: also to a connection told the same data last time (what changed is not
    /// in the data).
    pub fn broadcast_changed_with(&self, again: bool, name: &str, data: impl Fn(&Conn) -> Value) {
        for conn in self
            .live()
            .into_iter()
            .filter(|c| c.greeted.load(Ordering::SeqCst))
        {
            let data = data(&conn);
            let mut told = lock(&conn.told);
            if !again && told.get(name) == Some(&data) {
                continue;
            }
            let frame = ServerFrame::Event {
                name: name.to_owned(),
                project: None,
                data: data.clone(),
            };
            if conn.send_event(&frame) {
                told.insert(name.to_owned(), data);
            }
        }
    }

    pub fn forget_project(&self, project: &str) {
        for conn in self.live() {
            lock(&conn.subscriptions).remove(project);
        }
    }

    pub fn count(&self) -> usize {
        self.live().len()
    }

    /// Every live connection (the minute's look at the terminal's leases).
    pub fn connections(&self) -> Vec<Arc<Conn>> {
        self.live()
    }

    /// The connection an opening goes to: of the pages that reported `page.activity` through a relay that named
    /// their origin — one of `origins`, unless that is empty — a visible one before a hidden one, then the latest
    /// focus, then the latest report. A page that never reported (older than open files) is never chosen, nor one
    /// `takes` does not accept (the connection, and what it last reported).
    pub fn pick(
        &self,
        origins: &[String],
        takes: impl Fn(&Conn, &Activity) -> bool,
    ) -> Option<Arc<Conn>> {
        self.live()
            .into_iter()
            .filter(|c| {
                c.greeted.load(Ordering::SeqCst)
                    && c.origin
                        .get()
                        .is_some_and(|o| origins.is_empty() || origins.contains(o))
            })
            .filter_map(|c| {
                let a = (*lock(&c.activity))?;
                if !takes(&c, &a) {
                    return None;
                }
                Some(((a.visible, a.focused_at, a.reported_ms, c.id), c))
            })
            .max_by_key(|(key, _)| *key)
            .map(|(_, c)| c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_conn_keeps_its_peer() {
        let (unknown, _rx) = Conn::for_test_with_peer(None);
        assert_eq!(unknown.peer_sandboxed, None);
        assert!(!unknown.terminal_peer_known());
        let (known, _rx) = Conn::for_test_with_peer(Some(false));
        assert_eq!(known.peer_sandboxed, Some(false));
        assert!(known.terminal_peer_known());
    }
}
