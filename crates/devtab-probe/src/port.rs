//! A port the way Chrome opens one: the relay started as a child with the extension's origin as its argument,
//! frames on its standard input and output. Everything here is the page's side of the contract and nothing more —
//! the types are the API crate's own (`ClientFrame`, `ServerFrame`, `Welcome`), long answers are joined from
//! `chunk` frames with the API crate's `Reassembler`.

use devtab_companion_api::chunk::{Joined, Reassembler};
use devtab_companion_api::envelope::{ClientFrame, ServerFrame, Welcome};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::frames::{read_frame, write_frame};
use serde_json::Value;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// What Chrome accepts in one frame from a native host.
pub const MAX_FROM_HOST: usize = 1 << 20;
/// What the relay accepts from the page in one frame (`limits.relayMaxInBytes`).
pub const MAX_TO_HOST: usize = 64 << 20;

/// How long the tool waits for what must come — an answer, an event, a port's end, a program's: only a guard
/// against a hang, never a measure of the companion's speed (a check is about what came, not how fast).
pub const PATIENCE: Duration = Duration::from_secs(120);

/// How to start the relay: what Chrome would run.
#[derive(Debug, Clone)]
pub struct Launch {
    pub relay: PathBuf,
    pub origin: String,
    /// The environment added to the relay's (the rest is inherited, as from Chrome).
    pub env: Vec<(OsString, OsString)>,
}

/// One frame from the companion, joined when it came in chunks.
#[derive(Debug, Clone)]
pub struct Received {
    /// Milliseconds since the port was opened.
    pub at_ms: u64,
    /// Bytes of the frame on the wire (all chunks together for a joined one).
    pub bytes: usize,
    /// The largest single frame on the wire (the frame itself, or its largest chunk).
    pub largest: usize,
    /// How many `chunk` frames it came in (0: not chunked).
    pub chunks: u32,
    pub frame: ServerFrame,
}

enum Incoming {
    Frame(Received),
    Bad(String),
    Closed,
}

/// What waiting for the next frame gave.
#[derive(Debug)]
pub enum Next {
    Frame(Received),
    Timeout,
    Closed,
    /// A frame that is not a frame of the contract, or chunks out of order.
    Bad(String),
}

/// How a call ended.
#[derive(Debug, Clone)]
pub enum Outcome {
    Result(Value),
    Error(ErrorBody),
    Timeout,
    /// The port closed before an answer (with the last connection-level error, if one came).
    Closed(Option<ErrorBody>),
    /// Something that breaks the contract came instead of an answer.
    Bad(String),
}

/// A call and everything that came for it.
#[derive(Debug, Clone)]
pub struct Exchange {
    pub id: u64,
    pub method: String,
    pub params: Value,
    /// `stream` frames of this call, in order.
    pub streams: Vec<Received>,
    /// Events that arrived while the call ran (also kept by the port for `wait_event`).
    pub events: Vec<Received>,
    pub outcome: Outcome,
    pub elapsed: Duration,
    /// Whether a `cancel` was sent.
    pub cancelled: bool,
    /// The final frame (`result` or `error`) as received.
    pub last: Option<Received>,
}

impl Exchange {
    pub fn result(&self) -> Option<&Value> {
        match &self.outcome {
            Outcome::Result(v) => Some(v),
            _ => None,
        }
    }

    /// The error that answered the call — also one after which the companion closed the connection.
    pub fn error(&self) -> Option<&ErrorBody> {
        match &self.outcome {
            Outcome::Error(e) | Outcome::Closed(Some(e)) => Some(e),
            _ => None,
        }
    }

    /// Whether the connection closed with this call.
    pub fn outcome_closed(&self) -> bool {
        matches!(self.outcome, Outcome::Closed(_))
    }

    /// The error's code on the wire, when the call failed.
    pub fn error_code(&self) -> Option<&'static str> {
        self.error().map(|e| e.code.as_str())
    }

    /// The largest frame on the wire for this call.
    pub fn largest_frame(&self) -> usize {
        self.streams
            .iter()
            .chain(self.last.iter())
            .map(|r| r.largest)
            .max()
            .unwrap_or(0)
    }

    /// How many chunks the final answer came in.
    pub fn chunks(&self) -> u32 {
        self.last.as_ref().map_or(0, |r| r.chunks)
    }

    /// One line: `result`, `error <code>`, `timeout`, `closed`.
    pub fn summary(&self) -> String {
        match &self.outcome {
            Outcome::Result(_) => "result".to_owned(),
            Outcome::Error(e) => format!("error {}", e.code.as_str()),
            Outcome::Timeout => "no answer (timeout)".to_owned(),
            Outcome::Closed(Some(e)) => format!("port closed after error {}", e.code.as_str()),
            Outcome::Closed(None) => "port closed".to_owned(),
            Outcome::Bad(why) => format!("not a frame of the contract: {why}"),
        }
    }
}

/// Options of one call.
#[derive(Debug, Clone, Copy)]
pub struct CallOpts {
    pub timeout: Duration,
    /// Send `cancel` after this many `stream` frames (0: right after the call).
    pub cancel_after: Option<usize>,
}

impl Default for CallOpts {
    fn default() -> Self {
        Self {
            timeout: PATIENCE,
            cancel_after: None,
        }
    }
}

/// What the handshake gave.
#[derive(Debug, Clone)]
pub enum Hello {
    Welcome(Box<Welcome>),
    Error(ErrorBody),
    Timeout,
    Closed,
    Other(String),
}

/// An open port.
pub struct Port {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Incoming>,
    next_id: u64,
    events: VecDeque<Received>,
    closed: bool,
    /// The last connection-level error (`error` with a null id).
    pub last_error: Option<ErrorBody>,
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

impl Port {
    /// Starts the relay as Chrome does: the origin as the first argument (on Windows Chrome adds
    /// `--parent-window=<n>`; so does this), standard input and output as the port, nothing on standard error.
    pub fn open(launch: &Launch) -> io::Result<Self> {
        let mut cmd = Command::new(&launch.relay);
        cmd.arg(&launch.origin);
        if cfg!(windows) {
            cmd.arg("--parent-window=0");
        }
        let mut child = cmd
            .envs(launch.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take();
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("the relay has no standard output"))?;
        let (tx, rx) = mpsc::channel();
        let opened = Instant::now();
        std::thread::Builder::new()
            .name("probe-port".into())
            .spawn(move || {
                let mut joiner = Reassembler::default();
                let mut pending: (usize, usize, u32) = (0, 0, 0);
                loop {
                    let bytes = match read_frame(&mut stdout, MAX_FROM_HOST) {
                        Ok(Some(b)) => b,
                        Ok(None) => {
                            let _ = tx.send(Incoming::Closed);
                            return;
                        }
                        Err(e) => {
                            let _ = tx.send(Incoming::Bad(format!("reading a frame: {e}")));
                            let _ = tx.send(Incoming::Closed);
                            return;
                        }
                    };
                    let size = bytes.len();
                    let frame = match serde_json::from_slice::<ServerFrame>(&bytes) {
                        Ok(f) => f,
                        Err(e) => {
                            let _ =
                                tx.send(Incoming::Bad(format!("not a frame of the contract: {e}")));
                            continue;
                        }
                    };
                    let item = if let ServerFrame::Chunk {
                        seq, last, data, ..
                    } = &frame
                    {
                        pending = (pending.0 + size, pending.1.max(size), pending.2 + 1);
                        match joiner.push(*seq, *last, data) {
                            Ok(Joined::Pending) => continue,
                            Ok(Joined::Done(text)) => {
                                let (total, largest, count) = std::mem::take(&mut pending);
                                match serde_json::from_str::<ServerFrame>(&text) {
                                    Ok(frame) => Incoming::Frame(Received {
                                        at_ms: millis(opened.elapsed()),
                                        bytes: total,
                                        largest,
                                        chunks: count,
                                        frame,
                                    }),
                                    Err(e) => {
                                        Incoming::Bad(format!("joined chunks are not a frame: {e}"))
                                    }
                                }
                            }
                            Err(e) => {
                                pending = (0, 0, 0);
                                joiner = Reassembler::default();
                                Incoming::Bad(format!("chunks out of order: {e}"))
                            }
                        }
                    } else {
                        Incoming::Frame(Received {
                            at_ms: millis(opened.elapsed()),
                            bytes: size,
                            largest: size,
                            chunks: 0,
                            frame,
                        })
                    };
                    if tx.send(item).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self {
            child,
            stdin,
            rx,
            next_id: 1,
            events: VecDeque::new(),
            closed: false,
            last_error: None,
        })
    }

    /// Sends any JSON value as one frame (also frames the contract refuses, to see the refusal).
    pub fn send_value(&mut self, v: &Value) -> io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("the port is closed"))?;
        write_frame(stdin, v.to_string().as_bytes(), MAX_TO_HOST)?;
        stdin.flush()
    }

    /// Sends one frame of the contract.
    pub fn send(&mut self, frame: &ClientFrame) -> io::Result<()> {
        let v = serde_json::to_value(frame).map_err(io::Error::other)?;
        self.send_value(&v)
    }

    /// The next frame, waiting at most `timeout`. Events are also kept for [`Port::wait_event`].
    pub fn next(&mut self, timeout: Duration) -> Next {
        if self.closed {
            return Next::Closed;
        }
        match self.rx.recv_timeout(timeout) {
            Ok(Incoming::Frame(r)) => {
                if let ServerFrame::Error { id: None, error } = &r.frame {
                    self.last_error = Some(error.clone());
                }
                Next::Frame(r)
            }
            Ok(Incoming::Bad(why)) => Next::Bad(why),
            Ok(Incoming::Closed) | Err(RecvTimeoutError::Disconnected) => {
                self.closed = true;
                Next::Closed
            }
            Err(RecvTimeoutError::Timeout) => Next::Timeout,
        }
    }

    /// The handshake: `hello` and its answer.
    pub fn hello(
        &mut self,
        extension: &str,
        api: &[u32],
        install: Option<&str>,
        timeout: Duration,
    ) -> Hello {
        let frame = ClientFrame::Hello {
            address: None,
            extension: extension.to_owned(),
            api: api.to_vec(),
            install: install.map(str::to_owned),
            languages: None,
            profile: None,
        };
        if self.send(&frame).is_err() {
            return self.closed_hello(timeout);
        }
        self.answer_to_hello(timeout)
    }

    /// Waits for the answer to a `hello` sent by other means.
    pub fn answer_to_hello(&mut self, timeout: Duration) -> Hello {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next(left) {
                Next::Frame(r) => match r.frame {
                    ServerFrame::Welcome(w) => return Hello::Welcome(Box::new(w)),
                    ServerFrame::Error { error, .. } => return Hello::Error(error),
                    ServerFrame::Event { .. } => self.events.push_back(r),
                    other => return Hello::Other(format!("{other:?}")),
                },
                Next::Timeout => return Hello::Timeout,
                Next::Closed => return Hello::Closed,
                Next::Bad(why) => return Hello::Other(why),
            }
        }
    }

    fn closed_hello(&mut self, timeout: Duration) -> Hello {
        // The relay may have refused before reading: its error frame is still on the way.
        match self.next(timeout) {
            Next::Frame(Received {
                frame: ServerFrame::Error { error, .. },
                ..
            }) => Hello::Error(error),
            _ => Hello::Closed,
        }
    }

    /// The id the next call gets.
    pub fn peek_id(&self) -> u64 {
        self.next_id
    }

    /// Sends a call without waiting for its answer (the console); its id.
    pub fn send_call(&mut self, method: &str, params: Value) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&ClientFrame::Call {
            id,
            method: method.to_owned(),
            params,
        })?;
        Ok(id)
    }

    /// Sends `cancel` for a call.
    pub fn send_cancel(&mut self, id: u64) -> io::Result<()> {
        self.send(&ClientFrame::Cancel { id })
    }

    /// One call: sends it and collects its `stream` frames, the events on the way and the final `result` or
    /// `error`.
    pub fn call(&mut self, method: &str, params: Value, opts: CallOpts) -> Exchange {
        let id = self.next_id;
        self.next_id += 1;
        let started = Instant::now();
        let mut ex = Exchange {
            id,
            method: method.to_owned(),
            params: params.clone(),
            streams: Vec::new(),
            events: Vec::new(),
            outcome: Outcome::Timeout,
            elapsed: Duration::ZERO,
            cancelled: false,
            last: None,
        };
        let frame = ClientFrame::Call {
            id,
            method: method.to_owned(),
            params,
        };
        if self.send(&frame).is_err() {
            ex.outcome = Outcome::Closed(self.drain_closing_error());
            ex.elapsed = started.elapsed();
            return ex;
        }
        if opts.cancel_after == Some(0) {
            ex.cancelled = self.send(&ClientFrame::Cancel { id }).is_ok();
        }
        let deadline = started + opts.timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next(left) {
                Next::Frame(r) => match &r.frame {
                    ServerFrame::Result { id: i, result } if *i == id => {
                        ex.outcome = Outcome::Result(result.clone());
                        ex.last = Some(r);
                        break;
                    }
                    ServerFrame::Error { id: Some(i), error } if *i == id => {
                        ex.outcome = Outcome::Error(error.clone());
                        ex.last = Some(r);
                        break;
                    }
                    ServerFrame::Error { id: None, error } => {
                        // A connection-level error: the companion closes after it.
                        ex.outcome = Outcome::Closed(Some(error.clone()));
                        ex.last = Some(r);
                        break;
                    }
                    ServerFrame::Stream { id: i, .. } if *i == id => {
                        ex.streams.push(r);
                        if !ex.cancelled && opts.cancel_after.is_some_and(|n| ex.streams.len() >= n)
                        {
                            ex.cancelled = self.send(&ClientFrame::Cancel { id }).is_ok();
                        }
                    }
                    ServerFrame::Event { .. } => {
                        ex.events.push(r.clone());
                        self.events.push_back(r);
                    }
                    other => {
                        ex.outcome =
                            Outcome::Bad(format!("unexpected frame during call {id}: {other:?}"));
                        break;
                    }
                },
                Next::Timeout => {
                    ex.outcome = Outcome::Timeout;
                    break;
                }
                Next::Closed => {
                    ex.outcome = Outcome::Closed(self.last_error.clone());
                    break;
                }
                Next::Bad(why) => {
                    ex.outcome = Outcome::Bad(why);
                    break;
                }
            }
        }
        ex.elapsed = started.elapsed();
        ex
    }

    /// After a frame could not be sent: the relay is ending, and what it said last is still before its end. Reads up
    /// to that end (not for a while): the first error, else the last connection-level one.
    fn drain_closing_error(&mut self) -> Option<ErrorBody> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match self.next(deadline.saturating_duration_since(Instant::now())) {
                Next::Frame(r) => {
                    if let ServerFrame::Error { error, .. } = r.frame {
                        return Some(error);
                    }
                }
                Next::Bad(_) => {}
                Next::Timeout | Next::Closed => return self.last_error.clone(),
            }
        }
    }

    /// The next event named `name` (one kept from earlier first), waiting at most `timeout`.
    pub fn wait_event(&mut self, name: &str, timeout: Duration) -> Option<Received> {
        if let Some(pos) = self
            .events
            .iter()
            .position(|r| matches!(&r.frame, ServerFrame::Event { name: n, .. } if n == name))
        {
            return self.events.remove(pos);
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next(left) {
                Next::Frame(r) => {
                    if matches!(&r.frame, ServerFrame::Event { name: n, .. } if n == name) {
                        return Some(r);
                    }
                    if matches!(r.frame, ServerFrame::Event { .. }) {
                        self.events.push_back(r);
                    }
                }
                Next::Timeout | Next::Closed => return None,
                Next::Bad(_) => {}
            }
        }
    }

    /// Every event kept so far, and those that arrive within `wait`.
    pub fn drain_events(&mut self, wait: Duration) -> Vec<Received> {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.next(left) {
                Next::Frame(r) if matches!(r.frame, ServerFrame::Event { .. }) => {
                    self.events.push_back(r);
                }
                Next::Frame(_) | Next::Bad(_) => {}
                Next::Timeout | Next::Closed => break,
            }
        }
        self.events.drain(..).collect()
    }

    /// Closes the port as Chrome does (its end of the pipe) and waits for the relay; its exit code.
    pub fn close(mut self) -> Option<i32> {
        drop(self.stdin.take());
        let deadline = Instant::now() + PATIENCE;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.code(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = self.child.kill();
                    return self.child.wait().ok().and_then(|s| s.code());
                }
            }
        }
    }

    /// The relay's exit code once it ended by itself (after a refusal), waiting at most `timeout`.
    pub fn exit_code(&mut self, timeout: Duration) -> Option<i32> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.code(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => return None,
            }
        }
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if matches!(self.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
            if matches!(self.child.try_wait(), Ok(None)) {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
        }
    }
}
