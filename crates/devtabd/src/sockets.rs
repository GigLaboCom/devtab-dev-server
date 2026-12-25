//! The three sockets (§2.4): the role is given by the socket, not by the message. `browser.sock` speaks only the
//! browser's API and takes only the relay; `admin.sock` speaks only the command line's protocol; `open.sock` takes
//! only the helper `devtab-open` and understands one request, "open this file" or "open this link"
//! (`devtab_companion_api::open`). All
//! in `run/` (0700), all 0600, all refuse other users and sandboxed processes. No TCP port exists.

use crate::admin;
use crate::api::{self, Flow, conn::Conn};
use crate::confirm;
use crate::peer::{self, Role};
use crate::state::Supervisor;
use crate::sys;
use crate::sys::{UnixListener, UnixStream};
use devtab_companion_api::admin::{AdminRequest, AdminResponse};
use devtab_companion_api::envelope::ServerFrame;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::frames::{is_too_large, read_frame, write_frame};
use devtab_companion_api::layout::{ADMIN_SOCKET, BROWSER_SOCKET, Layout};
use devtab_companion_api::open::{
    ENTRY_FILE, ENTRY_URL, MAX_ANSWER_BYTES, MAX_REQUEST_BYTES, OPEN_SOCKET, OpenAnswer,
    OpenRequest,
};
use serde_json::json;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

/// The bound sockets.
pub struct Sockets {
    pub browser: UnixListener,
    pub admin: UnixListener,
    pub open: UnixListener,
}

fn bind_one(name: &str) -> io::Result<UnixListener> {
    // A socket left by a supervisor that died is replaced (the lock says none is running); anything else is not.
    match std::fs::symlink_metadata(name) {
        Ok(meta) if sys::is_socket(&meta, Path::new(name)) => std::fs::remove_file(name)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{name} exists and is not a socket"),
            ));
        }
        Err(_) => {}
    }
    sys::bind_socket(name)
}

/// Binds the sockets by name inside `run/` (a socket path holds only 104 bytes). Changes the working directory to
/// `run/`: call before other threads start.
pub fn bind(layout: &Layout) -> io::Result<Sockets> {
    std::env::set_current_dir(layout.run())?;
    Ok(Sockets {
        browser: bind_one(BROWSER_SOCKET)?,
        admin: bind_one(ADMIN_SOCKET)?,
        open: bind_one(OPEN_SOCKET)?,
    })
}

/// Removes the socket files (on a clean stop).
pub fn remove(layout: &Layout) {
    for name in [BROWSER_SOCKET, ADMIN_SOCKET, OPEN_SOCKET] {
        let path = layout.run().join(name);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| sys::is_socket(&m, &path)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Accept loops, one thread per socket and one per connection.
pub fn serve(sup: &Arc<Supervisor>, sockets: Sockets) {
    let browser_sup = sup.clone();
    let _ = std::thread::Builder::new()
        .name("browser-accept".into())
        .spawn(move || {
            let ids = AtomicU64::new(1);
            for stream in sockets.browser.incoming().flatten() {
                let sup = browser_sup.clone();
                let id = ids.fetch_add(1, Ordering::SeqCst);
                let _ = std::thread::Builder::new()
                    .name("browser-conn".into())
                    .spawn(move || browser(&sup, stream, id));
            }
        });
    let admin_sup = sup.clone();
    let _ = std::thread::Builder::new()
        .name("admin-accept".into())
        .spawn(move || {
            for stream in sockets.admin.incoming().flatten() {
                let sup = admin_sup.clone();
                let _ = std::thread::Builder::new()
                    .name("admin-conn".into())
                    .spawn(move || admin_conn(&sup, stream));
            }
        });
    let open_sup = sup.clone();
    let _ = std::thread::Builder::new()
        .name("open-accept".into())
        .spawn(move || {
            for stream in sockets.open.incoming().flatten() {
                let sup = open_sup.clone();
                let _ = std::thread::Builder::new()
                    .name("open-conn".into())
                    .spawn(move || open_conn(&sup, stream));
            }
        });
}

fn refuse_frame(
    stream: &mut UnixStream,
    code: ErrorCode,
    message: &str,
    data: Option<serde_json::Value>,
    max: usize,
) {
    let mut error = ErrorBody::new(code, message);
    if let Some(d) = data {
        error = error.with_data(d);
    }
    if let Ok(bytes) = serde_json::to_vec(&ServerFrame::Error { id: None, error }) {
        let _ = write_frame(stream, &bytes, max);
    }
}

/// One browser connection (through the relay).
pub fn browser(sup: &Arc<Supervisor>, mut stream: UnixStream, id: u64) {
    let out_max = usize::try_from(sup.limits.relay_max_out_bytes).unwrap_or(1 << 20);
    let peer = match peer::check(&stream, Role::Browser, sup.relay_path.as_slice()) {
        Ok(peer) => peer,
        Err(refusal) => {
            tracing::warn!("browser.sock refused {}", refusal.as_str());
            sup.journal.record(
                "browser",
                "connect",
                None,
                ErrorCode::PeerNotAllowed.as_str(),
                0,
            );
            refuse_frame(
                &mut stream,
                ErrorCode::PeerNotAllowed,
                "this process may not use the browser socket",
                None,
                out_max,
            );
            crate::sys::end_refused(&mut stream);
            return;
        }
    };
    let Some(_slot) = sup.browser_slots.try_take() else {
        sup.journal.record(
            "browser",
            "connect",
            None,
            ErrorCode::TooManyConnections.as_str(),
            0,
        );
        refuse_frame(
            &mut stream,
            ErrorCode::TooManyConnections,
            "the companion already serves as many browser connections as it allows",
            Some(json!({"limit": sup.limits.max_browser_connections})),
            out_max,
        );
        crate::sys::end_refused(&mut stream);
        return;
    };
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(256);
    let frame_max = usize::try_from(sup.limits.max_frame_bytes).unwrap_or(900 * 1024);
    let conn = Arc::new(Conn::new(id, tx, frame_max, peer.sandboxed).of_relay(peer.pid));
    let unwritten = conn.unwritten();
    let writer_thread = std::thread::Builder::new()
        .name("browser-write".into())
        .spawn(move || {
            for bytes in rx {
                let written = write_frame(&mut writer, &bytes, out_max).is_ok();
                let _ = unwritten.try_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |n| n.checked_sub(1),
                );
                if !written {
                    break;
                }
            }
        });
    let in_max = usize::try_from(sup.limits.max_request_bytes).unwrap_or(8 << 20);
    loop {
        match read_frame(&mut stream, in_max) {
            Ok(Some(bytes)) => {
                if api::handle_frame(sup, &conn, &bytes) == Flow::Close {
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => {
                if is_too_large(&e) {
                    conn.send(&ServerFrame::Error {
                        id: None,
                        error: ErrorBody::new(
                            ErrorCode::InvalidParams,
                            "the request is larger than the companion accepts",
                        )
                        .with_data(json!({"field": null})),
                    });
                }
                break;
            }
        }
    }
    // Stop what this connection still runs, let its queued frames go out, then close.
    for (request, window) in conn.stop_calls() {
        let _ = sup.server.invoke(
            &window,
            &devtab_server_client::Command::CancelRequest { request },
        );
    }
    drop(conn);
    if let Ok(handle) = writer_thread {
        let _ = handle.join();
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// One command-line connection: one request, the questions of a confirmation if any, one answer; or the mirror of
/// `devtab run`, which goes on after its answer (`admin::terminal_mirror`).
pub fn admin_conn(sup: &Arc<Supervisor>, mut stream: UnixStream) {
    const MAX: usize = 1 << 20;
    let peer = match peer::check(&stream, Role::Admin, &[]) {
        Ok(peer) => peer,
        Err(refusal) => {
            tracing::warn!("admin.sock refused {}", refusal.as_str());
            sup.journal.record(
                "devtab",
                "connect",
                None,
                ErrorCode::PeerNotAllowed.as_str(),
                0,
            );
            let answer = AdminResponse::Error {
                code: "peer-not-allowed".into(),
                message: "this process may not use the companion".into(),
            };
            if let Ok(bytes) = serde_json::to_vec(&answer) {
                let _ = write_frame(&mut stream, &bytes, MAX);
            }
            crate::sys::end_refused(&mut stream);
            return;
        }
    };
    let Ok(Some(bytes)) = read_frame(&mut stream, MAX) else {
        return;
    };
    let request: Result<AdminRequest, _> = serde_json::from_slice(&bytes);
    // `devtab run`'s mirror keeps its connection after the answer.
    if let Ok(AdminRequest::TerminalMirror {
        title,
        columns,
        rows,
    }) = &request
    {
        let caller = admin::AdminCaller {
            cwd: None,
            sandboxed: peer.sandboxed,
        };
        admin::terminal_mirror(sup, (title, *columns, *rows), &caller, stream);
        return;
    }
    // So does the menu bar program's, for as long as it can show the window to choose a folder.
    if matches!(request, Ok(AdminRequest::FolderWindow)) {
        crate::folder_window::serve(sup, stream);
        return;
    }
    let (answer, stop) = match request {
        Ok(AdminRequest::Stop) => (
            AdminResponse::Ok {
                result: json!({"stopping": true}),
            },
            true,
        ),
        Ok(request) => {
            // What the system says about the caller: its current folder, and whether it has a terminal (which
            // must agree with what `devtab` says about its own input).
            let tty = says_tty(&request) && sys::has_controlling_tty(peer.pid) == Some(true);
            let caller = admin::AdminCaller {
                cwd: sys::process_cwd(peer.pid),
                sandboxed: peer.sandboxed,
            };
            let answer = match stream.try_clone() {
                Ok(question_stream) => {
                    let confirmer = confirm::for_terminal(confirm::TtyConfirmer::new(
                        tty,
                        Box::new(confirm::tty::AdminPrompter {
                            stream: question_stream,
                        }),
                    ));
                    admin::handle(sup, &request, &caller, confirmer.as_ref())
                }
                Err(_) => AdminResponse::Error {
                    code: "internal".into(),
                    message: "the connection cannot be used".into(),
                },
            };
            (answer, false)
        }
        Err(_) => (
            AdminResponse::Error {
                code: "invalid-params".into(),
                message: "not a request of this companion".into(),
            },
            false,
        ),
    };
    if let Ok(bytes) = serde_json::to_vec(&answer) {
        let _ = write_frame(&mut stream, &bytes, MAX);
    }
    // The person's `update` handed over: the supervisor leaves for its helper once the answer is out.
    if let Some(code) = sup.updates.take_leave() {
        sup.update_system().leave(sup, code);
    }
    if stop {
        sup.journal.record("devtab", "stop", None, "ok", 0);
        // The person's stop: on Windows the task's repetition must not start the supervisor again.
        crate::sys::note_stopped(&sup.layout.stop_marker());
        crate::shutdown(sup);
    }
}

/// Whether `devtab` says that its input is a terminal.
fn says_tty(request: &AdminRequest) -> bool {
    matches!(
        request,
        AdminRequest::Add { tty: true, .. }
            | AdminRequest::Trust { tty: true, .. }
            | AdminRequest::EnvPathAdd { tty: true, .. }
            | AdminRequest::EnvKeep { tty: true, .. }
            | AdminRequest::HistoryPurge { tty: true, .. }
            | AdminRequest::HistoryKeep { tty: true, .. }
    )
}

fn answer_open(mut stream: &UnixStream, answer: &OpenAnswer) -> bool {
    serde_json::to_vec(answer)
        .is_ok_and(|bytes| write_frame(&mut stream, &bytes, MAX_ANSWER_BYTES).is_ok())
}

/// Whether the peer already sent more than its one request (read without waiting).
fn sent_more(stream: &mut UnixStream) -> bool {
    use std::io::Read as _;
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut byte = [0u8; 1];
    let more = matches!(stream.read(&mut byte), Ok(n) if n > 0);
    more || stream.set_nonblocking(false).is_err()
}

/// One connection of the helper: exactly one request, `{entry: "file", raw: <path>}` ("Open With", journal channel
/// `open-with`) or `{entry: "url", raw: <link>}` (a link, channel `link`, `crate::links`); an `accepted` frame once
/// the opening is made (before a page is told or a browser started), then what happened. A second request, an
/// unknown field or another entry is refused and opens nothing.
#[allow(clippy::too_many_lines)] // the checks of the one request, in their order
pub fn open_conn(sup: &Arc<Supervisor>, mut stream: UnixStream) {
    let started = sup.clock.now_ms();
    let refuse = |stream: &mut UnixStream, code: &str, message: &str| {
        sup.journal.record(
            "open-with",
            "open",
            None,
            code,
            sup.clock.now_ms().saturating_sub(started),
        );
        answer_open(
            stream,
            &OpenAnswer::Refused {
                code: code.into(),
                message: message.into(),
            },
        );
        crate::sys::end_refused(stream);
    };
    if let Err(refusal) = peer::check(&stream, Role::Open, &sup.open_helpers()) {
        tracing::warn!("open.sock refused {}", refusal.as_str());
        refuse(
            &mut stream,
            ErrorCode::PeerNotAllowed.as_str(),
            "this process may not use the companion's socket of Open With and links",
        );
        return;
    }
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let request = match read_frame(&mut stream, MAX_REQUEST_BYTES) {
        Ok(Some(bytes)) => serde_json::from_slice::<OpenRequest>(&bytes).ok(),
        _ => None,
    };
    let Some(request) = request else {
        refuse(
            &mut stream,
            "invalid-params",
            "not a request of this companion: {\"entry\": \"file\", \"raw\": <path>}",
        );
        return;
    };
    if sent_more(&mut stream) {
        refuse(
            &mut stream,
            "invalid-params",
            "one request per connection; nothing was opened",
        );
        return;
    }
    let accepted = |activate| {
        answer_open(&stream, &OpenAnswer::Accepted { activate });
    };
    let (channel, outcome) = match request.entry.as_str() {
        ENTRY_FILE => (
            "open-with",
            sup.open_from_system(&request.raw, &accepted)
                .map_err(|(code, message)| (code, message, None)),
        ),
        ENTRY_URL => (
            "link",
            sup.open_from_link(&request.raw, &accepted).map_err(|r| {
                let detail = json!({"entry": "link", "decided": "refused", "why": r.why});
                (r.code, r.message, Some(detail))
            }),
        ),
        _ => {
            refuse(
                &mut stream,
                "invalid-params",
                "only a file (entry \"file\") or a link (entry \"url\") is opened here",
            );
            return;
        }
    };
    let ms = sup.clock.now_ms().saturating_sub(started);
    match outcome {
        Ok(o) => {
            match (&o.file, &o.project) {
                (Some(file), _) => sup.journal.record_file(
                    channel,
                    "open",
                    Some(file),
                    "ok",
                    ms,
                    Some(o.detail.clone()),
                ),
                (None, project) => {
                    sup.journal.record_detail(
                        channel,
                        "open",
                        project.as_deref(),
                        "ok",
                        ms,
                        Some(o.detail.clone()),
                    );
                }
            }
            answer_open(
                &stream,
                &OpenAnswer::Done {
                    message: o.answer.sentences().join(" "),
                    target: o.answer.target.clone(),
                    display_path: o.answer.display_path.clone(),
                    mode: o.answer.mode.clone(),
                    reason: o.answer.reason.clone(),
                    delivered: o.answer.delivered,
                    browser: o.answer.browser.clone(),
                },
            );
        }
        Err((code, message, detail)) => {
            sup.journal
                .record_detail(channel, "open", None, &code, ms, detail);
            answer_open(&stream, &OpenAnswer::Refused { code, message });
        }
    }
}

/// The mode of a path, for `devtab doctor`.
pub fn mode_of(path: &Path) -> Option<u32> {
    crate::dirs::mode(path)
}
