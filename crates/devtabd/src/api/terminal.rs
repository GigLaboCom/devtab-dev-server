//! The terminal's methods (`terminal.*`, D79): the page watches and types into the companion's own sessions
//! (`crate::terminal`), as far as the terminal's position allows. The dispatcher checks the peer and the position
//! before any handler here (`api::refused_by_terminal`); a handler checks the parameters, builds every value the
//! sessions take from its own types (a folder only after the policy of paths), and answers without a path. No
//! server command, ever.

use super::{Call, invalid_field, params, to_value};
use crate::policy::paths::{self, not_found};
use crate::terminal::notice::{self, NoticeEvent};
use crate::terminal::pty::PtyStage;
use crate::terminal::shell::Background;
use crate::terminal::switch::SetBy;
use crate::terminal::{AttachPart, AttachStep, EndReason, SessionLine, Start, TermError};
use devtab_companion_api::admin::TerminalPosition;
use devtab_companion_api::base64;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    AttachEndReason, Empty, NoParams, NoticeKind, SessionOrigin, SessionState, TerminalAckParams,
    TerminalAttachEnd, TerminalAttachParams, TerminalAttachPart, TerminalBackground,
    TerminalEndParams, TerminalInputParams, TerminalNotified, TerminalNotifyParams,
    TerminalOpenParams, TerminalOpened, TerminalPositionSet, TerminalResizeParams, TerminalResized,
    TerminalSession, TerminalSessionEnded, TerminalSetPositionParams, TerminalStart, TerminalState,
};
use serde_json::{Value, json};
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

/// The one translation of the sessions' errors into the contract's.
pub fn term_error(e: TermError) -> ErrorBody {
    match e {
        TermError::SessionGone(id) => {
            let field = if id.starts_with("a_") {
                "attachment"
            } else {
                "session"
            };
            ErrorBody::new(
                ErrorCode::SessionGone,
                "no such terminal session or attachment: it ended, was dropped, or the companion restarted",
            )
            .with_data(json!({ field: id }))
        }
        TermError::ReadOnly(session) => ErrorBody::new(
            ErrorCode::SessionReadOnly,
            "the session was started in a terminal with `devtab run`: it may be watched, not typed into, resized \
             or ended from the page",
        )
        .with_data(json!({ "session": session })),
        TermError::TooMany { limit } => ErrorBody::new(
            ErrorCode::TooManySessions,
            "as many terminal sessions (or views of one session) as the companion allows are open",
        )
        .with_data(json!({ "limit": limit })),
        TermError::PtyFailed(stage) => {
            let (reason, message) = match stage {
                PtyStage::Open => ("open", "the pseudo-terminal could not be opened"),
                PtyStage::Spawn => ("spawn", "the shell could not be started"),
            };
            ErrorBody::new(ErrorCode::PtyFailed, message).with_data(json!({ "reason": reason }))
        }
        TermError::Invalid { field } => invalid_field(field, "the value is out of its bounds"),
    }
}

/// One enumeration among a method's parameters: its field (dotted for a nested one), the values it takes, and
/// whether it may be left out (or null).
type Choice<'a> = (&'a str, &'a [&'a str], bool);

/// Parameters whose enumerations name their field when the value is not one of them (serde names the value).
fn params_with_choices<T: serde::de::DeserializeOwned>(
    raw: Value,
    choices: &[Choice<'_>],
) -> Result<T, ErrorBody> {
    for (field, allowed, optional) in choices {
        let mut at = Some(&raw);
        for part in field.split('.') {
            at = at.and_then(|v| v.get(part));
        }
        let left_out = at.is_none_or(Value::is_null);
        let taken = at
            .and_then(Value::as_str)
            .is_some_and(|s| allowed.contains(&s));
        if !(taken || (left_out && *optional)) {
            return Err(invalid_field(
                field,
                "the value is not one the method takes",
            ));
        }
    }
    params(raw)
}

/// Columns and rows within the limits `welcome.limits` announces.
fn size(call: &Call, columns: u32, rows: u32) -> Result<(u16, u16), ErrorBody> {
    let limits = &call.sup.limits;
    let columns = u16::try_from(columns)
        .ok()
        .filter(|c| (2..=limits.max_terminal_columns).contains(&u64::from(*c)))
        .ok_or_else(|| invalid_field("columns", "columns are 2 to limits.maxTerminalColumns"))?;
    let rows = u16::try_from(rows)
        .ok()
        .filter(|r| (1..=limits.max_terminal_rows).contains(&u64::from(*r)))
        .ok_or_else(|| invalid_field("rows", "rows are 1 to limits.maxTerminalRows"))?;
    Ok((columns, rows))
}

fn session(line: SessionLine) -> TerminalSession {
    TerminalSession {
        session: line.session,
        origin: if line.origin == "person" {
            SessionOrigin::Person
        } else {
            SessionOrigin::Page
        },
        state: if line.state == "exited" {
            SessionState::Exited
        } else {
            SessionState::Running
        },
        code: line.code,
        title: line.title,
        columns: line.columns,
        rows: line.rows,
        started_ms: line.started_ms,
        viewers: line.viewers,
        busy: line.busy,
        end: line.end,
    }
}

/// `terminal.state`: open to every caller; the sessions only with a known peer and a position other than `off`.
pub fn state(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let chosen = call.sup.terminal_switch.current();
    let peer_known = call.conn.terminal_peer_known();
    let sessions = if peer_known && chosen.position != TerminalPosition::Off {
        call.sup.terminals.list().into_iter().map(session).collect()
    } else {
        Vec::new()
    };
    call.journal_skip();
    to_value(&TerminalState {
        position: chosen.position,
        position_since_ms: chosen.since_ms,
        peer_known,
        sessions,
    })
}

/// `terminal.setPosition`: the path of `devtab terminal` (`terminal.json`, the subscribers, `terminal.changed`), by
/// the page. A raise is the page's to make as much as a lowering: what an edition offers is the extension's (D81).
pub fn set_position(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalSetPositionParams =
        params_with_choices(raw, &[("position", &["off", "watch", "allow"], false)])?;
    let sup = &call.sup;
    let (Ok(s) | Err(s)) = sup.set_terminal_position(p.position, SetBy::Page, true);
    call.journal_detail(json!({
        "before": s.before.as_str(),
        "after": s.after.as_str(),
        "via": "page",
        "changed": s.changed,
        "kept": s.warning.is_none(),
        "ended": s.ended,
    }));
    let chosen = sup.terminal_switch.current();
    to_value(&TerminalPositionSet {
        position: chosen.position,
        position_since_ms: chosen.since_ms,
        changed: s.changed,
        ended: s.ended,
    })
}

/// `terminal.open`: the person's shell in the home folder, a project's folder (by the path rules) or where another
/// session's program is.
pub fn open(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalOpenParams = params_with_choices(
        raw,
        &[
            ("background", &["dark", "light"], true),
            ("start.kind", &["home", "project", "like"], false),
        ],
    )?;
    let (columns, rows) = size(call, p.columns, p.rows)?;
    let sup = &call.sup;
    let (start, kind) = match p.start {
        TerminalStart::Home => (Start::Home, "home"),
        TerminalStart::Project { project, path } => {
            let ctx = sup.project(&project)?;
            call.journal_project(&ctx.id);
            let rel = paths::parse(path.as_deref().unwrap_or(""), &sup.limits)?;
            let resolved = paths::resolve(&ctx.root, &rel)?;
            if !resolved.abs.as_path().is_dir() {
                return Err(not_found());
            }
            (
                Start::Folder(resolved.abs.as_path().to_path_buf()),
                "project",
            )
        }
        TerminalStart::Like { session } => (Start::Like(session), "like"),
    };
    let background = p.background.map(|b| match b {
        TerminalBackground::Dark => Background::Dark,
        TerminalBackground::Light => Background::Light,
    });
    let opened = sup
        .terminals
        .open_with(start, columns, rows, background, p.shell_marks)
        .map_err(term_error)?;
    call.journal_detail(json!({
        "session": opened.session,
        "start": kind,
        "marks": opened.marks.as_str(),
    }));
    let told = sup.clone();
    call.after_reply(move || told.tell_terminal());
    to_value(&TerminalOpened {
        session: opened.session,
        title: opened.title,
        marks: opened.marks,
    })
}

/// The longest run of a command `seconds` may say: a week.
pub const MAX_NOTICE_SECONDS: u32 = 604_800;

/// `terminal.notify`: a system notification about a session, through the menu bar program. The companion's own
/// words by default; the program's (`text`) only in `allow`, cleaned and bounded. Counted per connection and per
/// session; journaled without a word or a number.
pub fn notify(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalNotifyParams = params_with_choices(
        raw,
        &[
            ("kind", &["waiting", "finished", "failed", "message"], false),
            ("need", &["permission", "question", "auth"], true),
        ],
    )?;
    if p.need.is_some() && p.kind != NoticeKind::Waiting {
        return Err(invalid_field(
            "need",
            "only a waiting program needs something (`kind: waiting`)",
        ));
    }
    if p.seconds.is_some_and(|s| s > MAX_NOTICE_SECONDS) {
        return Err(invalid_field("seconds", "at most 604800 (a week)"));
    }
    let sup = &call.sup;
    let limits = sup.notices.limits();
    let own = match &p.text {
        None => None,
        Some(text) => {
            let position = sup.terminal_switch.current().position;
            if position < TerminalPosition::Allow {
                return Err(ErrorBody::new(
                    ErrorCode::TerminalNotAllowed,
                    format!(
                        "the terminal's position on this computer is `{}`; a notification in the program's own words                          (`text`) needs `allow`, without `text` the companion words it. `devtab terminal` sets it",
                        position.as_str()
                    ),
                )
                .with_data(json!({"position": position.as_str(), "needs": "allow"})));
            }
            let title = notice::clean(&text.title);
            let body = notice::clean(&text.body);
            for (field, value, max) in [
                ("text.title", &title, limits.title_chars),
                ("text.body", &body, limits.body_chars),
            ] {
                if value.is_empty() {
                    return Err(invalid_field(
                        field,
                        "nothing is left once control characters and white space are taken out",
                    ));
                }
                if value.chars().count() > max {
                    return Err(invalid_field(
                        field,
                        &format!("at most {max} characters once cleaned"),
                    ));
                }
            }
            Some((title, body))
        }
    };
    let Some(line) = sup.terminals.line_of(&p.session) else {
        return Err(term_error(TermError::SessionGone(p.session)));
    };
    let with_text = own.is_some();
    let (title, body) = own.unwrap_or_else(|| {
        let program = notice::clean(&line.title);
        let program = if program.is_empty() {
            notice::UNNAMED_PROGRAM.to_owned()
        } else {
            program
        };
        sup.notices.words(&NoticeEvent {
            kind: p.kind,
            need: p.need,
            seconds: p.seconds,
            code: p.code,
            program: &program,
        })
    });
    let posted = sup
        .notices
        .post(&call.conn, &line.session, title, body)
        .map_err(|wait| {
            ErrorBody::new(
                ErrorCode::RateLimited,
                "too many notifications: a connection may ask for `limits.terminalNoticesPerMinute` in a minute, \
                 one session's are ten seconds apart",
            )
            .with_data(json!({"retryAfterMs": wait}))
        })?;
    call.journal_detail(json!({
        "session": line.session,
        "kind": p.kind.as_str(),
        "text": with_text,
        "menuBar": posted.menu_bar.as_str(),
    }));
    to_value(&TerminalNotified {
        notice: posted.notice,
        menu_bar: posted.menu_bar,
    })
}

fn part(p: AttachPart) -> TerminalAttachPart {
    match p {
        AttachPart::Start {
            attachment,
            session,
            from,
            end,
            truncated,
            columns,
            rows,
            input,
            lead,
        } => TerminalAttachPart::Start {
            attachment,
            session,
            from,
            end,
            truncated,
            columns,
            rows,
            input,
            lead,
        },
        AttachPart::Output { offset, data } => TerminalAttachPart::Output {
            offset,
            data: base64::encode(&data),
        },
        AttachPart::Resize { columns, rows } => TerminalAttachPart::Resize { columns, rows },
        AttachPart::Input { input } => TerminalAttachPart::Input { input },
        AttachPart::Lead { lead } => TerminalAttachPart::Lead { lead },
        AttachPart::Lagging => TerminalAttachPart::Lagging,
        AttachPart::Skip { to } => TerminalAttachPart::Skip { to },
    }
}

fn reason(r: EndReason) -> AttachEndReason {
    match r {
        EndReason::Exited => AttachEndReason::Exited,
        EndReason::Ended => AttachEndReason::Ended,
        EndReason::Position => AttachEndReason::Position,
        EndReason::Dropped => AttachEndReason::Dropped,
    }
}

/// `terminal.attach`: a stream of its own until the session ends, the call is cancelled or the connection goes
/// (then the attachment goes too). Typing is allowed in the stream when the position is `allow`.
pub fn attach(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalAttachParams = params(raw)?;
    let sup = &call.sup;
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            super::conn::Cancel {
                flag: call.cancel.clone(),
                server: None,
            },
        );
    let input = sup.terminal_switch.current().position == TerminalPosition::Allow;
    let attachment = sup
        .terminals
        .attach(&p.session, p.from, input)
        .map_err(term_error)?;
    let mut bytes = 0u64;
    let end = loop {
        match attachment.next(&call.cancel) {
            AttachStep::Part(piece) => {
                if let AttachPart::Output { data, .. } = &piece {
                    bytes += u64::try_from(data.len()).unwrap_or(u64::MAX);
                }
                // A connection that is gone takes its attachments with it.
                if !call.stream(to_value(&part(piece))?) {
                    call.cancel.store(true, Ordering::SeqCst);
                }
            }
            AttachStep::End(end) => break end,
        }
    };
    drop(attachment);
    let cancelled = call.cancelled();
    let why = if cancelled {
        "cancelled"
    } else {
        end.reason.as_str()
    };
    call.journal_detail(json!({"session": p.session, "reason": why, "bytes": bytes}));
    if cancelled {
        return Err(ErrorBody::new(
            ErrorCode::Cancelled,
            "the call was cancelled",
        ));
    }
    to_value(&TerminalAttachEnd {
        reason: reason(end.reason),
        code: end.code,
    })
}

/// `terminal.ack`: credit for more output.
pub fn ack(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalAckParams = params(raw)?;
    call.sup
        .terminals
        .ack(&p.attachment, p.bytes)
        .map_err(term_error)?;
    call.journal_skip();
    to_value(&Empty {})
}

/// `terminal.input`: bytes typed into a page's session.
pub fn input(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalInputParams = params(raw)?;
    let max = call.sup.limits.max_terminal_input_bytes;
    let bytes = base64::decode(&p.data)
        .filter(|b| !b.is_empty() && u64::try_from(b.len()).is_ok_and(|n| n <= max))
        .ok_or_else(|| {
            invalid_field(
                "data",
                "data is base64 of 1 to limits.maxTerminalInputBytes bytes",
            )
        })?;
    call.sup
        .terminals
        .input(&p.attachment, &bytes)
        .map_err(term_error)?;
    call.journal_skip();
    to_value(&Empty {})
}

/// `terminal.resize`: the lead's size goes to the program; another attachment's does not.
pub fn resize(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalResizeParams = params(raw)?;
    let (columns, rows) = size(call, p.columns, p.rows)?;
    let applied = call
        .sup
        .terminals
        .resize(&p.attachment, columns, rows)
        .map_err(term_error)?;
    call.journal_skip();
    to_value(&TerminalResized { applied })
}

/// `terminal.end`: a page's session ends; an exited one's record goes.
pub fn end(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalEndParams = params(raw)?;
    let ended = call.sup.terminals.end(&p.session).map_err(term_error)?;
    call.journal_detail(json!({"session": p.session, "ended": ended}));
    to_value(&TerminalSessionEnded { ended })
}
