//! The browser's API (§4): the handshake, then calls dispatched through the allowlist. Order of checks for every
//! call: the method is in the allowlist and offered now (`log.write` only while the person accepts the page's
//! records); the supervisor-wide rate; for a terminal method, a peer the system said is not sandboxed and the
//! terminal's position (`refused_by_terminal`); the project exists (and its class allows the
//! method), or the open file exists (and its mode allows the method); for a write (`allowlist::PAUSED_WRITES`),
//! writing is not paused — all before the parameters' paths are looked at and before any server command. The relay's own frame naming the extension's origin is taken only as the very
//! first frame of a connection.

pub mod chunk;
pub mod classes;
pub mod completion;
pub mod conn;
pub mod events;
pub mod files;
pub mod files_write;
pub mod git_branch;
pub mod git_graph;
pub mod git_history;
pub mod git_push;
pub mod git_read;
pub mod git_remote;
pub mod git_write;
pub mod hello;
pub mod history;
pub mod history_marks;
pub mod index;
pub mod log;
pub mod open_files;
pub mod profiles;
pub mod projects;
pub mod scratch;
pub mod search;
pub mod symbols;
pub mod terminal;
pub mod tree;
pub mod update;

use crate::open_files::FileEntry;
use crate::policy::allowlist::{self, MethodRule};
use crate::state::{ProjectCtx, Supervisor, short_error};
use conn::{Cancel, Conn};
use devtab_companion_api::envelope::{ClientFrame, RelayFrame, ServerFrame};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::schema::Scope;
use devtab_server_client::{Command, ServerError, StreamItem};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};

/// One call being answered.
pub struct Call {
    pub sup: Arc<Supervisor>,
    pub conn: Arc<Conn>,
    pub id: u64,
    pub rule: &'static MethodRule,
    pub project: Option<ProjectCtx>,
    /// The open file of a method of open files (present by construction for `Scope::File` and `Scope::EditFile`).
    pub file: Option<FileEntry>,
    pub cancel: Arc<AtomicBool>,
    seq: AtomicU64,
    journal: Mutex<JournalNote>,
    /// What runs once the answer is queued (an event about what the call did comes after its answer).
    after: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

/// What the handler adds to the call's line in the journal.
#[derive(Debug, Default)]
struct JournalNote {
    /// Without paths or contents: counts, rule names.
    detail: Option<Value>,
    /// No line for this call (an automatic save inside a session: counted, told when the session ends).
    skip: bool,
    /// The open file the line names (a claim names the file it gave).
    file: Option<String>,
    /// The project the line names when the method found it among its parameters (`terminal.open`).
    project: Option<String>,
}

/// Parses parameters strictly; the error names the offending field when serde does.
pub fn params<T: DeserializeOwned>(value: Value) -> Result<T, ErrorBody> {
    let value = if value.is_null() { json!({}) } else { value };
    serde_json::from_value(value).map_err(|e| {
        let text = e.to_string();
        let field = text.split('`').nth(1).map(str::to_owned);
        ErrorBody::new(
            ErrorCode::InvalidParams,
            "the parameters do not match the method's schema",
        )
        .with_data(json!({ "field": field }))
    })
}

pub fn invalid_field(field: &str, message: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::InvalidParams, message).with_data(json!({ "field": field }))
}

/// A write while writing is paused.
pub fn paused() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Paused,
        "writing is paused; nothing was done. `devtab resume` in a terminal turns writing on again",
    )
}

pub fn internal() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Internal,
        "the companion could not answer; see `devtab doctor`",
    )
}

impl Call {
    /// The project of a project method (present by construction for `Scope::AnyProject`).
    pub fn project(&self) -> Result<&ProjectCtx, ErrorBody> {
        self.project.as_ref().ok_or_else(internal)
    }

    /// The open file of a method of open files.
    pub fn file(&self) -> Result<&FileEntry, ErrorBody> {
        self.file.as_ref().ok_or_else(internal)
    }

    fn server_error(&self, e: &ServerError) -> ErrorBody {
        tracing::warn!("{}: server error {}", self.rule.name, short_error(e));
        match e {
            ServerError::Closed => {
                ErrorBody::new(ErrorCode::ServerRestarting, "the server is restarting")
                    .with_data(json!({"retryAfterMs": 2000}))
            }
            e if e.is_not_found() => ErrorBody::new(ErrorCode::NotFound, "not found"),
            _ => internal(),
        }
    }

    fn allowed(&self, command: &Command) -> Result<(), ErrorBody> {
        if self.rule.commands.contains(&command.name()) {
            Ok(())
        } else {
            tracing::warn!(
                "{} tried {} outside its allowlist",
                self.rule.name,
                command.name()
            );
            Err(internal())
        }
    }

    /// A detail for the call's line in the journal (never a path, a name or a content).
    pub fn journal_detail(&self, detail: Value) {
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .detail = Some(detail);
    }

    /// The open file the call's line in the journal names (by its id).
    pub fn journal_file(&self, id: &str) {
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .file = Some(id.to_owned());
    }

    /// The project the call's line in the journal names, when the method found it among its parameters.
    pub fn journal_project(&self, id: &str) {
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .project = Some(id.to_owned());
    }

    /// Runs `f` once the call's answer is queued: an event about what the call did reaches its own page after the
    /// answer.
    pub fn after_reply(&self, f: impl FnOnce() + Send + 'static) {
        self.after
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(f));
    }

    fn run_after(&self) {
        let after = std::mem::take(&mut *self.after.lock().unwrap_or_else(PoisonError::into_inner));
        for f in after {
            f();
        }
    }

    /// No line in the journal for this call (when it succeeds).
    pub fn journal_skip(&self) {
        self.journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .skip = true;
    }

    fn journal_line(&self, outcome: &str, ms: u64) {
        // The debug log's line of every call, whether the journal has one: the same `conn` and `call` as the page's
        // own records, so that `devtab log tail --conn` shows both sides.
        tracing::debug!(
            conn = self.conn.id,
            call = self.id,
            method = self.rule.name,
            project = self.project.as_ref().map(|p| p.id.as_str()),
            file = self.file.as_ref().map(|f| f.id.as_str()),
            outcome,
            ms,
            "call finished"
        );
        let note =
            std::mem::take(&mut *self.journal.lock().unwrap_or_else(PoisonError::into_inner));
        if (note.skip && outcome == "ok") || allowlist::unjournaled(self.rule.name) {
            return;
        }
        if let Some(file) = note
            .file
            .or_else(|| self.file.as_ref().map(|f| f.id.clone()))
        {
            self.sup.journal.record_file(
                "browser",
                self.rule.name,
                Some(&file),
                outcome,
                ms,
                note.detail,
            );
            return;
        }
        self.sup.journal.record_detail(
            "browser",
            self.rule.name,
            note.project
                .as_deref()
                .or(self.project.as_ref().map(|p| p.id.as_str())),
            outcome,
            ms,
            note.detail,
        );
    }

    /// One server command whose own errors the caller maps first (`alreadyExists` → `exists`, …); the rest as
    /// [`Self::invoke`] maps them.
    pub fn invoke_mapping(
        &self,
        command: &Command,
        map: impl Fn(&ServerError) -> Option<ErrorBody>,
    ) -> Result<Value, ErrorBody> {
        self.allowed(command)?;
        let window = &self.project()?.window;
        self.sup
            .server
            .invoke(window, command)
            .map_err(|e| map(&e).unwrap_or_else(|| self.server_error(&e)))
    }

    /// One server command in the project's window, if the method's allowlist names it.
    pub fn invoke(&self, command: &Command) -> Result<Value, ErrorBody> {
        self.allowed(command)?;
        let window = &self.project()?.window;
        self.sup
            .server
            .invoke(window, command)
            .map_err(|e| self.server_error(&e))
    }

    /// The same, the answer parsed.
    pub fn invoke_as<T: DeserializeOwned>(&self, command: &Command) -> Result<T, ErrorBody> {
        let value = self.invoke(command)?;
        serde_json::from_value(value).map_err(|_| {
            tracing::warn!(
                "{}: unexpected answer to {}",
                self.rule.name,
                command.name()
            );
            internal()
        })
    }

    /// A streaming server command.
    pub fn invoke_stream(&self, command: &Command) -> Result<Receiver<StreamItem>, ErrorBody> {
        self.allowed(command)?;
        let window = &self.project()?.window;
        self.sup
            .server
            .invoke_stream(window, command)
            .map_err(|e| self.server_error(&e))
    }

    /// Sends one `stream` frame of this call.
    pub fn stream(&self, data: Value) -> bool {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        self.conn.send(&ServerFrame::Stream {
            id: self.id,
            seq,
            data,
        })
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

/// What to do with the connection after a frame.
#[derive(Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Close,
}

fn send_error(conn: &Conn, id: Option<u64>, error: ErrorBody) {
    conn.send(&ServerFrame::Error { id, error });
}

/// Handles one frame from the browser.
pub fn handle_frame(sup: &Arc<Supervisor>, conn: &Arc<Conn>, bytes: &[u8]) -> Flow {
    if !conn.started.swap(true, Ordering::SeqCst)
        && let Ok(RelayFrame::Relay { origin }) = serde_json::from_slice::<RelayFrame>(bytes)
    {
        conn.set_origin(origin);
        return Flow::Continue;
    }
    let Ok(frame) = serde_json::from_slice::<ClientFrame>(bytes) else {
        let greeted = conn.greeted.load(Ordering::SeqCst);
        send_error(
            conn,
            None,
            ErrorBody::new(ErrorCode::InvalidParams, "the frame is not a valid message"),
        );
        return if greeted { Flow::Continue } else { Flow::Close };
    };
    if !conn.greeted.load(Ordering::SeqCst) {
        return hello::handle(sup, conn, frame);
    }
    match frame {
        ClientFrame::Hello { .. } => {
            send_error(
                conn,
                None,
                ErrorBody::new(ErrorCode::InvalidParams, "hello was already received"),
            );
            Flow::Continue
        }
        ClientFrame::Cancel { id } => {
            cancel(sup, conn, id);
            Flow::Continue
        }
        ClientFrame::Call { id, method, params } => {
            call(sup, conn, id, &method, params);
            Flow::Continue
        }
    }
}

fn cancel(sup: &Arc<Supervisor>, conn: &Conn, id: u64) {
    let entry = conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
    if let Some(Cancel { flag, server }) = entry {
        flag.store(true, Ordering::SeqCst);
        if let Some((request, window)) = server {
            let _ = sup
                .server
                .invoke(&window, &Command::CancelRequest { request });
        }
    }
}

/// A token of the call's budget: completion has one of its own, so that a person typing never starves the page's
/// reads, nor they the editor; so has the terminal, and the question whether a path in its output is there one more
/// on top. Then, for a terminal method, the terminal's rule; then the page's browser profile (`profiles::refused`).
fn admit(
    sup: &Supervisor,
    conn: &Conn,
    rule: &MethodRule,
    params: &Value,
) -> Result<(), ErrorBody> {
    if allowlist::completion(rule.name) {
        sup.completions.take()?;
    } else if allowlist::terminal_budget(rule.name) {
        sup.terminal_calls.take()?;
        if allowlist::resolve_budget(rule.name) {
            sup.terminal_resolves.take()?;
        }
    } else {
        sup.reads.take()?;
    }
    refused_by_terminal(sup, conn, rule.scope)?;
    // Which browser profile asks: what another one holds is answered as what is not there.
    profiles::refused(sup, &sup.holder(conn), rule, params)
}

fn call(sup: &Arc<Supervisor>, conn: &Arc<Conn>, id: u64, method: &str, params: Value) {
    let started = sup.clock.now_ms();
    let Some(rule) = allowlist::rule(method).filter(|r| sup.offers(r.name)) else {
        send_error(
            conn,
            Some(id),
            ErrorBody::new(
                ErrorCode::UnknownMethod,
                "this companion does not offer that method",
            )
            .with_data(json!({ "method": method.chars().take(64).collect::<String>() })),
        );
        sup.journal.record(
            "browser",
            "unknown",
            None,
            ErrorCode::UnknownMethod.as_str(),
            0,
        );
        return;
    };
    let finish = |project: Option<&str>, outcome: &str| {
        if allowlist::unjournaled(rule.name) {
            return;
        }
        sup.journal.record(
            "browser",
            rule.name,
            project,
            outcome,
            sup.clock.now_ms().saturating_sub(started),
        );
    };
    if let Err(e) = admit(sup, conn, rule, &params) {
        finish(None, e.code.as_str());
        send_error(conn, Some(id), e);
        return;
    }
    let project = match project_of(sup, rule, &params) {
        Ok(project) => project,
        Err((pid, e)) => {
            finish(pid.as_deref(), e.code.as_str());
            send_error(conn, Some(id), e);
            return;
        }
    };
    let file = match file_of(sup, rule, &params) {
        Ok(file) => file,
        Err((fid, e)) => {
            sup.journal.record_file(
                "browser",
                rule.name,
                fid.as_deref(),
                e.code.as_str(),
                sup.clock.now_ms().saturating_sub(started),
                None,
            );
            send_error(conn, Some(id), e);
            return;
        }
    };
    let call = Call {
        sup: sup.clone(),
        conn: conn.clone(),
        id,
        rule,
        project,
        file,
        cancel: Arc::new(AtomicBool::new(false)),
        seq: AtomicU64::new(0),
        journal: Mutex::new(JournalNote::default()),
        after: Mutex::new(Vec::new()),
    };
    if held_back(&call, started) {
        return;
    }
    if rule.streams || rule.waits {
        // Streaming calls and calls that may wait for the person run on their own thread so that `cancel` frames
        // are read meanwhile.
        let sup = sup.clone();
        let _ = std::thread::Builder::new()
            .name("call-stream".into())
            .spawn(move || {
                let result = (call.rule.handler)(&call, params);
                call.conn
                    .cancels
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&call.id);
                let outcome = result.as_ref().map_or_else(|e| e.code.as_str(), |_| "ok");
                call.journal_line(outcome, sup.clock.now_ms().saturating_sub(started));
                reply(&call.conn, call.id, result);
                call.run_after();
            });
        return;
    }
    let result = (rule.handler)(&call, params);
    call.journal_line(
        result.as_ref().map_or_else(|e| e.code.as_str(), |_| "ok"),
        sup.clock.now_ms().saturating_sub(started),
    );
    reply(conn, id, result);
    call.run_after();
}

/// The terminal's rule, before any handler (D79): every method of a terminal scope needs a peer the system said is
/// not sandboxed (`terminal-unsafe-peer`); `TerminalWatch` the position `watch` or `allow`, `TerminalInput` the
/// position `allow` (`terminal-not-allowed`); `TerminalSwitch` takes any position.
fn refused_by_terminal(sup: &Supervisor, conn: &Conn, scope: Scope) -> Result<(), ErrorBody> {
    use devtab_companion_api::admin::TerminalPosition;
    let needs = match scope {
        Scope::TerminalWatch => TerminalPosition::Watch,
        Scope::TerminalInput => TerminalPosition::Allow,
        Scope::TerminalSwitch => TerminalPosition::Off,
        _ => return Ok(()),
    };
    if !conn.terminal_peer_known() {
        return Err(ErrorBody::new(
            ErrorCode::TerminalUnsafePeer,
            "the companion cannot tell that this caller is not sandboxed, so no terminal method is open to it; see \
             `devtab doctor`",
        ));
    }
    let position = sup.terminal_switch.current().position;
    if position < needs {
        return Err(ErrorBody::new(
            ErrorCode::TerminalNotAllowed,
            format!(
                "the terminal's position on this computer is `{}`; this needs `{}`{}. `devtab terminal` sets it",
                position.as_str(),
                needs.as_str(),
                if needs == TerminalPosition::Watch {
                    " or `allow`"
                } else {
                    ""
                }
            ),
        )
        .with_data(json!({"position": position.as_str(), "needs": needs.as_str()})));
    }
    Ok(())
}

/// What every call goes through before its handler: the person typing or writing in the page holds an update's
/// installation for ten quiet minutes (`crate::update::is_activity`); a write while writing is paused is refused.
fn held_back(call: &Call, started: u64) -> bool {
    if crate::update::is_activity(call.rule.name) {
        call.sup.update_activity();
    }
    refused_while_paused(call, started)
}

/// A write while writing is paused (`allowlist::PAUSED_WRITES`): answered `paused`, with its line in the journal
/// (the project or the open file it named). True when refused.
fn refused_while_paused(call: &Call, started: u64) -> bool {
    let sup = &call.sup;
    if !allowlist::paused_write(call.rule.name) || !sup.writes_paused() {
        return false;
    }
    let e = paused();
    let ms = sup.clock.now_ms().saturating_sub(started);
    match &call.file {
        Some(f) => {
            sup.journal.record_file(
                "browser",
                call.rule.name,
                Some(&f.id),
                e.code.as_str(),
                ms,
                None,
            );
        }
        None => sup.journal.record(
            "browser",
            call.rule.name,
            call.project.as_ref().map(|p| p.id.as_str()),
            e.code.as_str(),
            ms,
        ),
    }
    send_error(&call.conn, Some(call.id), e);
    true
}

/// The project a call names, checked before its parameters are looked at: it exists, and its class allows the
/// method. On refusal, the project's id when it was found (for the journal) and the error.
fn project_of(
    sup: &Supervisor,
    rule: &MethodRule,
    params: &Value,
) -> Result<Option<ProjectCtx>, (Option<String>, ErrorBody)> {
    if matches!(
        rule.scope,
        Scope::Companion
            | Scope::File
            | Scope::EditFile
            | Scope::TerminalWatch
            | Scope::TerminalInput
            | Scope::TerminalSwitch
    ) {
        return Ok(None);
    }
    let Some(pid) = params.get("project").and_then(Value::as_str) else {
        return Err((None, invalid_field("project", "the method needs a project")));
    };
    let p = sup.project(pid).map_err(|e| (None, e))?;
    if !crate::policy::classes::method_allowed(rule.scope, p.class) {
        return Err((
            Some(p.id),
            ErrorBody::new(
                ErrorCode::NotMine,
                "the project is read-only (view); this needs a writable one",
            ),
        ));
    }
    Ok(Some(p))
}

/// The open file a call names, checked before its parameters are looked at: it is in the list (one replaced, moved
/// or become a symlink falls to read-only here), and its mode allows the method. On refusal, the file's id when it
/// was found (for the journal) and the error.
fn file_of(
    sup: &Supervisor,
    rule: &MethodRule,
    params: &Value,
) -> Result<Option<FileEntry>, (Option<String>, ErrorBody)> {
    if !matches!(rule.scope, Scope::File | Scope::EditFile) {
        return Ok(None);
    }
    let Some(fid) = params.get("file").and_then(Value::as_str) else {
        return Err((None, invalid_field("file", "the method needs an open file")));
    };
    let missing = || {
        (
            None,
            ErrorBody::new(ErrorCode::NotFound, "no such open file"),
        )
    };
    if !crate::open_files::valid_id(fid) {
        return Err(missing());
    }
    sup.prune_open_files();
    let f = sup.open_file(fid).ok_or_else(missing)?;
    if rule.scope == Scope::EditFile {
        let (mode, reason) = sup.file_mode(&f);
        if mode == devtab_companion_api::methods::FileMode::Read {
            return Err((Some(f.id), open_files::not_editable(reason)));
        }
    }
    Ok(Some(f))
}

fn reply(conn: &Conn, id: u64, result: Result<Value, ErrorBody>) {
    match result {
        Ok(result) => conn.send(&ServerFrame::Result { id, result }),
        Err(error) => conn.send(&ServerFrame::Error {
            id: Some(id),
            error,
        }),
    };
}

/// SHA-256 (hex) of a text.
pub fn text_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    devtab_server_client::pin::hex(&Sha256::digest(text.as_bytes()))
}

/// Serialises a result.
pub fn to_value<T: serde::Serialize>(value: &T) -> Result<Value, ErrorBody> {
    serde_json::to_value(value).map_err(|_| internal())
}
