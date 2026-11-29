//! JSON-RPC 2.0 with `Content-Length` framing over the server's channel (in memory inside `devtabd`, a process's stdio
//! in the tests), on plain threads: one reader thread routes answers to waiting callers, `event` notifications to a
//! callback and `channel` values to streams; the server's own requests (`plugin_secret`) are answered `null`.

use crate::commands::{Command, Window};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// The largest message body the client accepts from the server.
pub const MAX_BODY: usize = 256 * 1024 * 1024;

/// A failed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerError {
    /// The server's channel is closed (it ended or was stopped).
    Closed,
    /// No answer in time.
    Timeout,
    /// A protocol-level error (unknown command, bad parameters): code and plain text.
    Rpc { code: i64, message: String },
    /// A command's own error (`IdeError`): its kind (`notFound`, `invalidInput`, `unavailable`, …) and text.
    Ide { kind: String, message: String },
    /// An answer that is not what the protocol says.
    Protocol(String),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServerError::Closed => f.write_str("the server is not running"),
            ServerError::Timeout => f.write_str("the server did not answer in time"),
            ServerError::Rpc { code, message } => write!(f, "server error {code}: {message}"),
            ServerError::Ide { kind, message } => write!(f, "server error {kind}: {message}"),
            ServerError::Protocol(m) => write!(f, "server protocol error: {m}"),
        }
    }
}

impl std::error::Error for ServerError {}

impl ServerError {
    /// Whether the error is a command's `notFound`.
    pub fn is_not_found(&self) -> bool {
        matches!(self, ServerError::Ide { kind, .. } if kind == "notFound")
    }

    fn from_rpc(code: i64, message: String) -> Self {
        // Errors of commands carry their `IdeError` as JSON in the message.
        if let Ok(Value::Object(e)) = serde_json::from_str::<Value>(&message)
            && let (Some(kind), Some(text)) =
                (e.get("kind").and_then(Value::as_str), e.get("message"))
        {
            return ServerError::Ide {
                kind: kind.to_owned(),
                message: text.as_str().unwrap_or_default().to_owned(),
            };
        }
        ServerError::Rpc { code, message }
    }
}

/// The protocol requests besides `invoke`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Initialize,
    Commands,
}

/// A value of a streaming command, then its end.
#[derive(Debug)]
pub enum StreamItem {
    Data(Value),
    Done(Result<Value, ServerError>),
}

type Reply = Result<Value, ServerError>;
type EventHandler = Box<dyn Fn(Option<String>, Value) + Send + Sync>;

struct Shared {
    writer: Mutex<Box<dyn Write + Send>>,
    pending: Mutex<HashMap<u64, Sender<Reply>>>,
    streams: Mutex<HashMap<u64, Sender<StreamItem>>>,
    next_id: AtomicU64,
    closed: AtomicBool,
}

/// A connection to one server process.
#[derive(Clone)]
pub struct Client {
    shared: Arc<Shared>,
}

/// Reads one `Content-Length` framed message. `Ok(None)` at a clean end of stream.
pub fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return if length.is_none() {
                Ok(None)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "end of stream inside headers",
                ))
            };
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if let Some(len) = length {
                break read_body(reader, len).map(Some);
            }
            continue; // blank lines before the headers
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            let len: usize = value
                .trim()
                .parse()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad Content-Length"))?;
            if len > MAX_BODY {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "message too large",
                ));
            }
            length = Some(len);
        }
    }
}

fn read_body(reader: &mut impl Read, len: usize) -> io::Result<Vec<u8>> {
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    Ok(body)
}

/// Writes one framed message.
pub fn write_message(writer: &mut impl Write, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(&body);
    writer.write_all(&out)?;
    writer.flush()
}

impl Client {
    /// Starts the reader thread over `reader`; `on_event` gets every `event` notification (window, event);
    /// `on_close` runs once when the stream ends.
    pub fn start(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        on_event: EventHandler,
        on_close: Box<dyn FnOnce() + Send>,
    ) -> Self {
        let shared = Arc::new(Shared {
            writer: Mutex::new(Box::new(writer)),
            pending: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
        });
        let client = Client {
            shared: shared.clone(),
        };
        let reader_client = client.clone();
        std::thread::Builder::new()
            .name("server-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(reader);
                while let Ok(Some(body)) = read_message(&mut reader) {
                    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
                        continue;
                    };
                    reader_client.route(&message, &on_event);
                }
                reader_client.close_all();
                on_close();
            })
            .map_or_else(|_| client.close_all(), |_| ());
        client
    }

    fn route(&self, message: &Value, on_event: &EventHandler) {
        let method = message.get("method").and_then(Value::as_str);
        let id = message.get("id").and_then(Value::as_u64);
        match (method, id) {
            (None, Some(id)) => {
                let reply = if let Some(error) = message.get("error") {
                    let code = error
                        .get("code")
                        .and_then(Value::as_i64)
                        .unwrap_or_default();
                    let text = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    Err(ServerError::from_rpc(code, text))
                } else {
                    Ok(message.get("result").cloned().unwrap_or(Value::Null))
                };
                let waiter = lock(&self.shared.pending).remove(&id);
                if let Some(tx) = waiter {
                    let _ = tx.send(reply);
                }
            }
            (Some("event"), None) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let window = params
                    .get("window")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                on_event(window, params.get("event").cloned().unwrap_or(Value::Null));
            }
            (Some("channel"), None) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                if let Some(channel) = params.get("id").and_then(Value::as_u64) {
                    let data = params.get("data").cloned().unwrap_or(Value::Null);
                    if let Some(tx) = lock(&self.shared.streams).get(&channel) {
                        let _ = tx.send(StreamItem::Data(data));
                    }
                }
            }
            (Some(method), Some(id)) => {
                // The server's own requests: the only one in protocol 2 is `plugin_secret`, answered "none".
                let answer = if method == "plugin_secret" {
                    json!({"jsonrpc": "2.0", "id": id, "result": null})
                } else {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}})
                };
                let _ = write_message(&mut *lock(&self.shared.writer), &answer);
            }
            _ => {}
        }
    }

    fn close_all(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        for (_, tx) in lock(&self.shared.pending).drain() {
            let _ = tx.send(Err(ServerError::Closed));
        }
        for (_, tx) in lock(&self.shared.streams).drain() {
            let _ = tx.send(StreamItem::Done(Err(ServerError::Closed)));
        }
    }

    /// Closes the server's input — its normal signal to stop. Requests after this fail with `Closed`.
    pub fn close_input(&self) {
        *lock(&self.shared.writer) = Box::new(io::sink());
        self.shared.closed.store(true, Ordering::SeqCst);
    }

    /// Whether the server's channel has closed.
    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::SeqCst)
    }

    fn send_request(
        &self,
        method: &str,
        params: &Value,
    ) -> Result<(u64, Receiver<Reply>), ServerError> {
        if self.is_closed() {
            return Err(ServerError::Closed);
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        lock(&self.shared.pending).insert(id, tx);
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if write_message(&mut *lock(&self.shared.writer), &message).is_err() {
            lock(&self.shared.pending).remove(&id);
            return Err(ServerError::Closed);
        }
        Ok((id, rx))
    }

    fn wait(&self, id: u64, rx: &Receiver<Reply>, timeout: Duration) -> Reply {
        match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                lock(&self.shared.pending).remove(&id);
                Err(ServerError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ServerError::Closed),
        }
    }

    /// A protocol request: only `initialize` and `commands` (commands go through [`Client::invoke`]).
    pub fn request(&self, method: Protocol, params: &Value, timeout: Duration) -> Reply {
        let name = match method {
            Protocol::Initialize => "initialize",
            Protocol::Commands => "commands",
        };
        let (id, rx) = self.send_request(name, params)?;
        self.wait(id, &rx, timeout)
    }

    /// One command in a window.
    pub fn invoke(&self, window: &Window, command: &Command, timeout: Duration) -> Reply {
        let params =
            json!({"window": window.as_str(), "cmd": command.name(), "args": command.args(None)});
        let (id, rx) = self.send_request("invoke", &params)?;
        self.wait(id, &rx, timeout)
    }

    /// A streaming command: its values, then `Done` with the command's result.
    pub fn invoke_stream(
        &self,
        window: &Window,
        command: &Command,
    ) -> Result<Receiver<StreamItem>, ServerError> {
        let channel = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        lock(&self.shared.streams).insert(channel, tx.clone());
        let params = json!({"window": window.as_str(), "cmd": command.name(), "args": command.args(Some(channel))});
        let (_, reply_rx) = match self.send_request("invoke", &params) {
            Ok(sent) => sent,
            Err(e) => {
                lock(&self.shared.streams).remove(&channel);
                return Err(e);
            }
        };
        let shared = self.shared.clone();
        std::thread::Builder::new()
            .name("server-stream".into())
            .spawn(move || {
                let reply = reply_rx.recv().unwrap_or(Err(ServerError::Closed));
                // Values sent before the reply are already queued: the reader routes in order.
                lock(&shared.streams).remove(&channel);
                let _ = tx.send(StreamItem::Done(reply));
            })
            .map_err(|e| ServerError::Protocol(e.to_string()))?;
        Ok(rx)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn framing_round_trips_and_tolerates_header_case_and_bare_newlines() {
        let mut buf = Vec::new();
        write_message(&mut buf, &json!({"a": 1})).unwrap();
        let mut r = Cursor::new(buf);
        assert_eq!(read_message(&mut r).unwrap().unwrap(), br#"{"a":1}"#);
        assert!(read_message(&mut r).unwrap().is_none());
        let mut r = Cursor::new(b"\ncontent-length: 2\nX-Other: y\n\n{}".to_vec());
        assert_eq!(read_message(&mut r).unwrap().unwrap(), b"{}");
    }

    #[test]
    fn oversized_and_broken_frames_are_errors() {
        let mut r = Cursor::new(format!("Content-Length: {}\r\n\r\n", MAX_BODY + 1).into_bytes());
        assert!(read_message(&mut r).is_err());
        let mut r = Cursor::new(b"Content-Length: x\r\n\r\n".to_vec());
        assert!(read_message(&mut r).is_err());
        let mut r = Cursor::new(b"Content-Length: 10\r\n\r\n{}".to_vec());
        assert!(read_message(&mut r).is_err());
    }

    #[test]
    fn command_errors_are_unwrapped() {
        let e = ServerError::from_rpc(
            -32603,
            r#"{"kind":"notFound","message":"no such file","data":null}"#.into(),
        );
        assert!(e.is_not_found());
        let e = ServerError::from_rpc(-32601, "command x is not available remotely".into());
        assert!(matches!(e, ServerError::Rpc { code: -32601, .. }));
    }
}
