//! The terminal's methods (`terminal.*`, D79): the page watches and types into the companion's own sessions
//! (`crate::terminal`), as far as the terminal's position allows. The dispatcher checks the peer and the position
//! before any handler here (`api::refused_by_terminal`); a handler checks the parameters, builds every value the
//! sessions take from its own types (a folder only after the policy of paths), and answers without a path. No
//! server command, ever.

use super::{Call, invalid_field, params, to_value};
use crate::policy::paths::{self, not_found};
use crate::terminal::pty::PtyStage;
use crate::terminal::shell::Background;
use crate::terminal::switch::SetBy;
use crate::terminal::{AttachPart, AttachStep, EndReason, SessionLine, Start, TermError};
use devtab_companion_api::admin::TerminalPosition;
use devtab_companion_api::base64;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    AttachEndReason, Empty, NoParams, SessionOrigin, SessionState, TerminalAckParams,
    TerminalAttachEnd, TerminalAttachParams, TerminalAttachPart, TerminalBackground,
    TerminalEndParams, TerminalInputParams, TerminalOpenParams, TerminalOpened,
    TerminalPositionSet, TerminalResizeParams, TerminalResized, TerminalSession,
    TerminalSessionEnded, TerminalSetPositionParams, TerminalStart, TerminalState,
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
        TermError::TooMany {
            limit,
            without_view: None,
        } => ErrorBody::new(
            ErrorCode::TooManySessions,
            "as many views of this terminal session as the companion allows are open",
        )
        .with_data(json!({ "limit": limit })),
        TermError::TooMany {
            limit,
            without_view: Some(without_view),
        } => ErrorBody::new(
            ErrorCode::TooManySessions,
            "as many terminal sessions as the companion allows are open; end the ones without a view that are not \
             needed",
        )
        .with_data(json!({ "limit": limit, "withoutView": without_view })),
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
        without_view_since_ms: line.without_view.map(|w| w.since_wall_ms),
        ends_at_ms: line.ends_at_ms,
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
        lost_after_ms: call.sup.terminal_lost.current().lost_after.ms(),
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
        .open_with(start, columns, rows, background)
        .map_err(term_error)?;
    call.journal_detail(json!({"session": opened.session, "start": kind}));
    let told = sup.clone();
    call.after_reply(move || told.tell_terminal());
    to_value(&TerminalOpened {
        session: opened.session,
        title: opened.title,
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
    // In the connection's book of leases while the stream lasts (`terminal.lease`).
    let _held = Held::new(call, &attachment.id);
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

/// An attachment in its connection's book of leases, until dropped.
struct Held<'a> {
    call: &'a Call,
    attachment: String,
}

impl<'a> Held<'a> {
    fn new(call: &'a Call, attachment: &str) -> Self {
        call.conn
            .leases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hold(
                attachment.to_owned(),
                call.sup.clock.awake_ms(),
                call.cancel.clone(),
            );
        Self {
            call,
            attachment: attachment.to_owned(),
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.call
            .conn
            .leases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .release(&self.attachment);
    }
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

/// `terminal.lease`: the attachments of this connection that open pages still hold; one older than
/// `LEASE_INTERVAL_MS` that the list leaves out is detached (its stream ends with `cancelled`).
pub fn lease(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: devtab_companion_api::methods::TerminalLeaseParams = params(raw)?;
    let limits = &call.sup.limits;
    let most = limits
        .max_terminal_sessions
        .saturating_mul(limits.max_terminal_viewers);
    if u64::try_from(p.attachments.len()).unwrap_or(u64::MAX) > most {
        return Err(invalid_field(
            "attachments",
            "at most limits.maxTerminalSessions × limits.maxTerminalViewers attachments",
        ));
    }
    let now = call.sup.clock.awake_ms();
    let dropped = call
        .conn
        .leases
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .lease(&p.attachments, now);
    let dropped = call.sup.drop_leased(dropped);
    call.journal_skip();
    to_value(&devtab_companion_api::methods::TerminalLeased { dropped })
}

/// `terminal.setLostAfter`: the path of `devtab terminal lost-after` (`terminal-lost.json`, `terminal.changed`), by
/// the page, in any position: the setting guards nothing (a page that may keep a shell may keep a view open).
pub fn set_lost_after(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let words: Vec<&str> = crate::terminal::lost::LostAfter::ALL
        .iter()
        .map(|a| a.word())
        .collect();
    let p: devtab_companion_api::methods::TerminalSetLostAfterParams =
        params_with_choices(raw, &[("after", &words, false)])?;
    let s = call.sup.set_terminal_lost_after(p.after, SetBy::Page);
    call.journal_detail(json!({
        "before": s.before.word(),
        "after": s.after.word(),
        "via": "page",
        "changed": s.changed,
        "kept": s.warning.is_none(),
    }));
    to_value(&devtab_companion_api::methods::TerminalLostAfterSet {
        lost_after_ms: call.sup.terminal_lost.current().lost_after.ms(),
        changed: s.changed,
    })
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
