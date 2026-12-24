//! The terminal's methods (`terminal.*`, D79): the page watches and types into the companion's own sessions
//! (`crate::terminal`), as far as the terminal's position allows. The dispatcher checks the peer and the position
//! before any handler here (`api::refused_by_terminal`); a handler checks the parameters, builds every value the
//! sessions take from its own types (a folder only after the policy of paths), and answers without a path. No
//! server command, ever. At `allow` the page may also ask about a path it read in a session's output and open what
//! the person clicked there (`resolve_path`, `open_path`; an address with `open_address` at `watch` too, as a click
//! on a link in other terminals): the companion takes the text apart
//! (`terminal::paths`), finds the path itself and hands it to the editor, the file manager, the system's default
//! program or browser (`sys::Opener`) — never a shell. An image the page shows is opened for the page itself
//! (`terminal::images`) and read again by `read_image`, its type told by its first bytes (`terminal::image`).

use super::files::{read_bytes, too_large};
use super::open_files::mtime_ms;
use super::{Call, invalid_field, params, to_value};
use crate::open_files::{Counted, FileEntry, Target, read_text_bytes};
use crate::policy::paths::{self, not_found};
use crate::policy::places::{self, Decision, Entry, Facts, Place};
use crate::profiles::{Holder, Thing};
use crate::state::{Supervisor, lock};
use crate::sys::Unavailable;
use crate::terminal::find_path::{self, Ask, Counts, Limits, Outcome, StartKind, ViewKind};
use crate::terminal::image::{self, ImageKind, Sniffed};
use crate::terminal::images;
use crate::terminal::local_path::allowed;
use crate::terminal::notice::{self, NoticeEvent};
use crate::terminal::path_worker::{self, Busy, FsSource, Late};
use crate::terminal::paths as links;
use crate::terminal::pty::PtyStage;
use crate::terminal::shell::Background;
use crate::terminal::switch::SetBy;
use crate::terminal::{AttachPart, AttachStep, EndReason, SessionLine, Start, TermError};
use devtab_companion_api::admin::{EXIT_CODES, TerminalPosition};
use devtab_companion_api::base64;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    AttachEndReason, Empty, FileMode, NoParams, NoticeKind, OpenedVia, SessionOrigin, SessionState,
    TerminalAckParams, TerminalAddressOpened, TerminalAttachEnd, TerminalAttachParams,
    TerminalAttachPart, TerminalBackground, TerminalEndParams, TerminalFindPathMissing,
    TerminalFindPathMissingReason, TerminalFindPathParams, TerminalImage, TerminalImageType,
    TerminalInputParams, TerminalNotified, TerminalNotifyParams, TerminalOpenAction,
    TerminalOpenAddressParams, TerminalOpenParams, TerminalOpenPathParams, TerminalOpened,
    TerminalPathFound, TerminalPathFoundIn, TerminalPathKind, TerminalPathMissing,
    TerminalPathMissingReason, TerminalPathOpened, TerminalPathPlace, TerminalPathResolved,
    TerminalPathSpan, TerminalPathStartKind, TerminalPathView, TerminalPositionSet,
    TerminalReadImageParams, TerminalResizeParams, TerminalResized, TerminalResolvePathParams,
    TerminalSession, TerminalSessionEnded, TerminalSetPositionParams, TerminalStart, TerminalState,
};
use serde_json::{Value, json};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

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
        let holder = call.sup.holder(&call.conn);
        call.sup
            .terminals
            .list()
            .into_iter()
            .filter(|line| Supervisor::sees_session(&holder, line.owner.as_deref()))
            .map(session)
            .collect()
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
        .open_with(
            sup.own_id(&call.conn).ok(),
            start,
            columns,
            rows,
            background,
            p.shell_marks,
        )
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
    if p.code.is_some_and(|c| !EXIT_CODES.contains(&c)) {
        return Err(invalid_field(
            "code",
            "an exit code: -2147483648 to 4294967295 (Windows's codes are unsigned 32-bit numbers)",
        ));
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
                        "the terminal's position on this computer is `{}`; a notification in the program's own words (`text`) needs `allow`, without `text` the companion words it. `devtab terminal` sets it",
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

/// The one answer of `terminal.openPath` for a path that is not there and for one not opened that way (a secret
/// place, a file that runs by itself): the page cannot tell them apart.
fn no_such_path() -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, "no such file or folder")
}

/// A path read in a session's output that is there.
struct Located {
    /// As the text named it, joined to its folder (not canonical): the place of an opening is judged on both.
    given: PathBuf,
    canonical: PathBuf,
    kind: TerminalPathKind,
    /// From 1, as the text named them.
    line: Option<u32>,
    column: Option<u32>,
    /// The added project holding it and the path inside; `None` outside them, inside `.git`, or for a path not
    /// written in UTF-8.
    place: Option<TerminalPathPlace>,
}

/// What looking a path up gave: what is there and what else was asked of it, or why nothing is.
type Looked<T> = Result<(Located, T), TerminalPathMissingReason>;

/// How long a path may take the disk.
#[derive(Clone, Copy)]
enum Patience {
    /// The pointer rests on it: as `terminal.findPath` (`limits.terminalPathMs`), and not at all while the session's
    /// thread is on another question. The page asks again at the next hover.
    Hover,
    /// The person clicked: [`CLICK_MS`], the session's click before it included.
    Click,
}

/// How long a click waits for a slow disk (one that has to wake, a file being scanned), in ms.
const CLICK_MS: u64 = 2000;

/// How long an image of at most `limits.maxTerminalImageBytes` may take to read, in ms.
const IMAGE_MS: u64 = 10_000;

/// The text the page read in a session's output, taken apart and looked up on disk (`terminal.resolvePath`, and
/// again for `terminal.openPath`: the companion does not take the page's word for it). `session-gone` when there
/// is no such session; a text out of the rules is `invalid-params` (`text`).
///
/// The disk is asked on a thread of the session's and for no longer than `patience` allows: a disk that hangs (a mapped
/// drive whose server is gone) holds no other call of the page. `Late` past that time. `also` is asked there, in the
/// same time, about what was found.
fn locate<T: Send + 'static>(
    call: &Call,
    session: &str,
    text: &str,
    base: Option<&str>,
    patience: Patience,
    also: impl FnOnce(&Supervisor, &Located) -> T + Send + 'static,
) -> Result<Result<Looked<T>, Late>, ErrorBody> {
    let sup = &call.sup;
    if !links::text_allowed(text, sup.limits.max_terminal_path_chars) {
        return Err(invalid_field(
            "text",
            "text is 1 to limits.maxTerminalPathChars characters, no control character",
        ));
    }
    if base.is_some_and(|b| !links::text_allowed(b, sup.limits.max_terminal_path_chars)) {
        return Err(invalid_field(
            "base",
            "base is 1 to limits.maxTerminalPathChars characters, no control character",
        ));
    }
    // A folder on a network (the program's own, or a base) is never looked up from the text.
    let session_folder = sup
        .terminals
        .folder_of(session)
        .map_err(term_error)?
        .and_then(|f| allowed(&f));
    let Some(parsed) = links::parse_path_text(text) else {
        return Ok(Ok(Err(TerminalPathMissingReason::Missing)));
    };
    let home = sup.terminals.home();
    // A base stands for the session's folder: it changes only a relative text.
    let folder = match base {
        Some(b) => links::locate(b, &home, session_folder.as_deref()).and_then(|f| allowed(&f)),
        None => session_folder,
    };
    let Some(given) = links::locate(&parsed.path, &home, folder.as_deref()) else {
        return Ok(Ok(Err(TerminalPathMissingReason::NoDirectory)));
    };
    let Some(given) = allowed(&given) else {
        return Ok(Ok(Err(TerminalPathMissingReason::Missing)));
    };
    // Not there as written, but written with a space: perhaps a name with another kind of space (U+202F before
    // `PM`), or in another case, read as a plain space on the screen. The same walk as `terminal.findPath`, from
    // the start of the text, on the session's thread; only a path that is the whole text counts.
    let spaced = parsed.path.chars().any(char::is_whitespace)
        && !parsed.path.starts_with(char::is_whitespace);
    let chars: Vec<char> = parsed.path.chars().collect();
    let kind = match links::form(&parsed.path) {
        links::PathForm::Relative => StartKind::Line,
        _ => StartKind::Root,
    };
    let job_sup = Arc::clone(sup);
    let holder = sup.holder(&call.conn);
    let job = move || {
        let on_disk = |path: &Path| on_disk(&job_sup, &holder, path, parsed.line, parsed.column);
        let found = on_disk(&given).or_else(|| {
            let path =
                spaced.then(|| walk_whole(&job_sup, &chars, kind, folder.as_deref(), &home))??;
            on_disk(&path)
        });
        let Some(found) = found else {
            return if path_worker::unanswered() {
                Err(Late::Time)
            } else {
                Ok(Err(TerminalPathMissingReason::Missing))
            };
        };
        let more = also(&job_sup, &found);
        Ok(Ok((found, more)))
    };
    let alive = |session: &str| sup.terminals.line_of(session).is_some();
    let answer = match patience {
        Patience::Hover => {
            sup.path_workers.retain(alive);
            sup.path_workers
                .submit(session, job)
                .map_err(|Busy| Late::Busy)
                .and_then(|p| p.wait(&*sup.clock, sup.limits.terminal_path_ms + 5))
        }
        Patience::Click => {
            sup.click_workers.retain(alive);
            sup.click_workers.ask(session, &*sup.clock, CLICK_MS, job)
        }
    };
    Ok(answer.flatten())
}

/// It could not be told, and may be asked again.
fn disk_busy(message: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::RateLimited, message).with_data(json!({"retryAfterMs": 1000}))
}

/// A click or an image with no answer: `rate-limited`, as the hover's, and the words say whether the disk was asked at
/// all. Never `not-found`: whether the file is there is not known.
fn too_late(late: Late) -> ErrorBody {
    match late {
        Late::Busy => disk_busy("the disk is busy; try again"),
        Late::Time => disk_busy("the disk did not answer in time; try again"),
    }
}

/// On the question's thread: its answer, but for a "no such file" that only says that the disk did not answer.
fn known<T>(answer: Result<T, ErrorBody>) -> Result<T, ErrorBody> {
    answer.map_err(|e| {
        if e.code == ErrorCode::NotFound && path_worker::unanswered() {
            too_late(Late::Time)
        } else {
            e
        }
    })
}

/// Why a file could not be read is not told by its reader: the disk is asked about it once more.
fn ask_why(path: &Path) {
    let _ = path_worker::heard(std::fs::symlink_metadata(path));
}

/// The path `chars` spells as a whole, walked as `terminal.findPath` does.
fn walk_whole(
    sup: &Supervisor,
    chars: &[char],
    kind: StartKind,
    folder: Option<&Path>,
    home: &Path,
) -> Option<PathBuf> {
    let starts = [find_path::Start { at: 0, kind }];
    let ask = Ask {
        text: chars,
        hover: 0,
        starts: &starts,
        bases: &[],
        folder,
        home,
        views: &[ViewKind::Plain],
    };
    let mut source = FsSource::new(sup.clock.clone(), sup.local_paths());
    let (outcome, _) = find_path::find(&ask, &walk_limits(sup), &mut source);
    match outcome {
        Outcome::Found(hit) if hit.start == 0 && hit.end == chars.len() => Some(hit.path),
        _ => None,
    }
}

/// A path joined to its folder, looked up: its canonical path, a file or a folder, its place among the projects.
/// `None` when it is not there, is a device, a socket or a pipe (none of these is opened or shown), or would lead to
/// another computer (`terminal::local_path`).
fn on_disk(
    sup: &Supervisor,
    holder: &Holder,
    given: &Path,
    line: Option<u32>,
    column: Option<u32>,
) -> Option<Located> {
    let given = allowed(given)?;
    let there = sup.local_paths().resolve(&given)?;
    let canonical = path_worker::heard(devtab_companion_api::platform::canonicalize(there))?;
    let meta = path_worker::heard(std::fs::symlink_metadata(&canonical))?;
    // A name written with a slash after it is a folder's.
    let kind = if meta.is_file() && !given.as_os_str().as_encoded_bytes().ends_with(b"/") {
        TerminalPathKind::File
    } else if meta.is_dir() {
        TerminalPathKind::Folder
    } else {
        return None;
    };
    let place = project_place(sup, holder, &canonical);
    Some(Located {
        given,
        canonical,
        kind,
        line,
        column,
        place,
    })
}

/// The added project whose root holds `canonical` (the deepest one the page's browser profile holds) and the path
/// inside it, by the companion's path rules: nothing inside `.git`, nothing not written in UTF-8.
fn project_place(sup: &Supervisor, holder: &Holder, canonical: &Path) -> Option<TerminalPathPlace> {
    let (project, root) = {
        let config = lock(&sup.config);
        config
            .projects
            .iter()
            .filter(|p| canonical.starts_with(&p.root))
            .filter(|p| sup.sees(holder, Thing::Project, &p.id))
            .max_by_key(|p| p.root.components().count())
            .map(|p| (p.id.clone(), p.root.clone()))?
    };
    let inner = canonical.strip_prefix(&root).ok()?;
    if paths::has_git_segment(inner) {
        return None;
    }
    let path = paths::rel_text(inner)?;
    Some(TerminalPathPlace { project, path })
}

/// `terminal.resolvePath`: whether a path the page read in a session's output is there, a file or a folder, and
/// where among the added projects. Never an absolute path. No journal line when it answers (there are many).
pub fn resolve_path(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalResolvePathParams = params(raw)?;
    let found = locate(
        call,
        &p.session,
        &p.text,
        None,
        Patience::Hover,
        shows_image,
    )?;
    // Not `missing`, which the page keeps: it could not be told, and is asked again at the next hover.
    let found = found.map_err(|_| disk_busy("the disk did not answer in time; ask again"))?;
    let answer = match found {
        Ok((found, image)) => TerminalPathResolved::Found(TerminalPathFound {
            found: true,
            kind: found.kind,
            image,
            line: found.line,
            column: found.column,
            place: found.place,
        }),
        Err(reason) => TerminalPathResolved::Missing(TerminalPathMissing {
            found: false,
            reason,
        }),
    };
    call.journal_skip();
    to_value(&answer)
}

/// `image: true` of an answer: a file the page may open whose first bytes are an image it shows.
fn shows_image(sup: &Supervisor, found: &Located) -> Option<bool> {
    (found.kind == TerminalPathKind::File
        && may_open(sup, found)
        && matches!(sniff_head(&found.canonical), Sniffed::Image(_)))
    .then_some(true)
}

/// A field of `terminal.findPath` out of its rules.
fn find_field(field: &str) -> ErrorBody {
    let message = match field {
        "hover" => "hover is a character of text that is not white space",
        "starts" => {
            "starts are 1 to limits.maxTerminalPathStarts, each at or before hover, no two of one kind at one place"
        }
        "bases" => {
            "bases are 0 to limits.maxTerminalPathBases texts of 1 to limits.maxTerminalPathChars characters, no \
             control character"
        }
        _ => "views are not empty and have no repeats",
    };
    invalid_field(field, message)
}

/// The ceilings of a walk, from `limits.terminalPath*`.
fn walk_limits(sup: &Supervisor) -> Limits {
    let l = &sup.limits;
    Limits {
        readdirs: u32::try_from(l.terminal_path_readdirs).unwrap_or(u32::MAX),
        dir_entries: usize::try_from(l.terminal_path_dir_entries).unwrap_or(usize::MAX),
        stats: u32::try_from(l.terminal_path_stats).unwrap_or(u32::MAX),
        ms: l.terminal_path_ms,
    }
}

/// What the session's thread answers: the answer, and what the walk cost.
type Walked = (TerminalPathFoundIn, Counts);

/// The walk of `terminal.findPath` on the session's thread, and what it found looked up as `terminal.resolvePath`
/// looks a path up.
fn walk(sup: &Supervisor, holder: &Holder, ask: &Ask<'_>) -> Walked {
    let limits = walk_limits(sup);
    let mut source = FsSource::new(sup.clock.clone(), sup.local_paths());
    let (outcome, counts) = find_path::find(ask, &limits, &mut source);
    let missing = |reason| {
        TerminalPathFoundIn::Missing(TerminalFindPathMissing {
            found: false,
            reason,
        })
    };
    // `too-slow` may be asked again, `missing` the page keeps.
    let not_found = || {
        missing(if path_worker::unanswered() {
            TerminalFindPathMissingReason::TooSlow
        } else {
            TerminalFindPathMissingReason::Missing
        })
    };
    let answer = match outcome {
        Outcome::Found(hit) => match on_disk(sup, holder, &hit.path, hit.line, hit.column) {
            Some(found) => TerminalPathFoundIn::Found(TerminalPathSpan {
                found: true,
                start: u32::try_from(hit.start).unwrap_or(u32::MAX),
                end: u32::try_from(hit.end).unwrap_or(u32::MAX),
                kind: found.kind,
                image: shows_image(sup, &found),
                line: found.line,
                column: found.column,
                place: found.place,
                base: hit.base.and_then(|b| u32::try_from(b).ok()),
                view: match hit.view {
                    ViewKind::Plain => TerminalPathView::Plain,
                    ViewKind::Unescaped => TerminalPathView::Unescaped,
                    ViewKind::Percent => TerminalPathView::Percent,
                },
            }),
            None => not_found(),
        },
        Outcome::Missing => not_found(),
        Outcome::NoDirectory => missing(TerminalFindPathMissingReason::NoDirectory),
        Outcome::TooSlow => missing(TerminalFindPathMissingReason::TooSlow),
    };
    (answer, counts)
}

/// `terminal.findPath`: where the path with spaces under the pointer ends. The companion walks the folders from
/// each start on the session's own thread (`terminal::path_worker`), reading the names in them to compare with the
/// text (`terminal::find_path`), and answers offsets into the text — never a name it read, never an absolute path.
/// No journal line when it answers but `too-slow`, whose line has counts only: never the text, a base or a path.
#[allow(clippy::too_many_lines)] // the checks of the question, in their order, then the walk
pub fn find_path(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalFindPathParams = params(raw)?;
    let sup = &call.sup;
    let l = &sup.limits;
    if !links::text_allowed(&p.text, l.max_terminal_path_chars) {
        return Err(invalid_field(
            "text",
            "text is 1 to limits.maxTerminalPathChars characters, no control character",
        ));
    }
    let text: Vec<char> = p.text.chars().collect();
    let hover = usize::try_from(p.hover)
        .ok()
        .filter(|&h| h < text.len() && !text[h].is_whitespace())
        .ok_or_else(|| find_field("hover"))?;
    let mut starts = Vec::with_capacity(p.starts.len());
    for s in &p.starts {
        let at = usize::try_from(s.at).unwrap_or(usize::MAX);
        let kind = match s.kind {
            TerminalPathStartKind::Root => StartKind::Root,
            TerminalPathStartKind::Quoted => StartKind::Quoted,
            TerminalPathStartKind::Line => StartKind::Line,
            TerminalPathStartKind::Word => StartKind::Word,
            TerminalPathStartKind::Style => StartKind::Style,
        };
        let start = find_path::Start { at, kind };
        if at > hover || starts.contains(&start) {
            return Err(find_field("starts"));
        }
        starts.push(start);
    }
    if starts.is_empty() || starts.len() as u64 > l.max_terminal_path_starts {
        return Err(find_field("starts"));
    }
    if p.bases.len() as u64 > l.max_terminal_path_bases
        || !p
            .bases
            .iter()
            .all(|b| links::text_allowed(b, l.max_terminal_path_chars))
    {
        return Err(find_field("bases"));
    }
    let mut views = Vec::with_capacity(p.views.len());
    for v in &p.views {
        let v = match v {
            TerminalPathView::Plain => ViewKind::Plain,
            TerminalPathView::Unescaped => ViewKind::Unescaped,
            TerminalPathView::Percent => ViewKind::Percent,
        };
        if views.contains(&v) {
            return Err(find_field("views"));
        }
        views.push(v);
    }
    if views.is_empty() {
        return Err(find_field("views"));
    }
    let folder = sup
        .terminals
        .folder_of(&p.session)
        .map_err(term_error)?
        .and_then(|f| allowed(&f));
    let home = sup.terminals.home();
    // A base that names no folder finds nothing in the walk: left out without a word.
    let bases: Vec<(usize, PathBuf)> = p
        .bases
        .iter()
        .enumerate()
        .filter_map(|(i, b)| links::locate(b, &home, folder.as_deref()).map(|at| (i, at)))
        .filter_map(|(i, at)| allowed(&at).map(|at| (i, at)))
        .collect();
    sup.path_workers
        .retain(|session| sup.terminals.line_of(session).is_some());
    let (n_starts, n_bases) = (starts.len(), p.bases.len());
    let job_sup = Arc::clone(sup);
    let holder = sup.holder(&call.conn);
    let job = move || {
        let ask = Ask {
            text: &text,
            hover,
            starts: &starts,
            bases: &bases,
            folder: folder.as_deref(),
            home: &home,
            views: &views,
        };
        walk(&job_sup, &holder, &ask)
    };
    let began = sup.clock.now_ms();
    let (answer, counts, why) = match sup.path_workers.submit(&p.session, job) {
        Err(Busy) => (None, None, "busy"),
        // The walk keeps to the time itself; a little more for the looking up of what it found.
        Ok(pending) => match pending.wait(&*sup.clock, l.terminal_path_ms + 5) {
            Ok((answer, counts)) => (Some(answer), Some(counts), "time"),
            Err(Late::Busy) => (None, None, "busy"),
            Err(Late::Time) => (None, None, "time"),
        },
    };
    let answer = answer.unwrap_or(TerminalPathFoundIn::Missing(TerminalFindPathMissing {
        found: false,
        reason: TerminalFindPathMissingReason::TooSlow,
    }));
    match &answer {
        TerminalPathFoundIn::Missing(TerminalFindPathMissing {
            reason: TerminalFindPathMissingReason::TooSlow,
            ..
        }) => {
            let mut detail = json!({
                "session": p.session,
                "reason": "too-slow",
                "why": why,
                "starts": n_starts,
                "bases": n_bases,
                "ms": sup.clock.now_ms().saturating_sub(began),
            });
            if let Some(c) = counts {
                detail["readdirs"] = json!(c.readdirs);
                detail["stats"] = json!(c.stats);
            }
            call.journal_detail(detail);
        }
        _ => call.journal_skip(),
    }
    to_value(&answer)
}

/// A count of `limits.opensPerTenSeconds` for a click in a terminal's output that does not wait for a page.
fn count_click(call: &Call) -> Result<(), ErrorBody> {
    let sup = &call.sup;
    sup.room_for_an_opening(sup.clock.now_ms(), Counted::TerminalPage, false)
}

/// `reveal-unavailable`, `browser-unavailable`, `open-unavailable`, with the reason the system gave.
fn unavailable(code: ErrorCode, why: Unavailable) -> ErrorBody {
    let (reason, message) = match (code, why) {
        (ErrorCode::RevealUnavailable, Unavailable::NoOpener | Unavailable::NoAssociation) => (
            "no-file-manager",
            "there is no file manager to show it in (on Linux: no xdg-open, or no graphical session)",
        ),
        (ErrorCode::RevealUnavailable, Unavailable::Failed) => {
            ("failed", "the file manager could not be started")
        }
        (ErrorCode::BrowserUnavailable, Unavailable::NoOpener | Unavailable::NoAssociation) => (
            "no-opener",
            "there is nothing to open the address with (on Linux: no xdg-open, or no graphical session)",
        ),
        (ErrorCode::BrowserUnavailable, Unavailable::Failed) => {
            ("failed", "the system's browser could not be started")
        }
        (_, Unavailable::NoOpener) => (
            "no-opener",
            "there is nothing to open the file with (on Linux: no xdg-open, or no graphical session)",
        ),
        (_, Unavailable::NoAssociation) => (
            "no-association",
            "the system has no program for this type of file",
        ),
        (_, Unavailable::Failed) => ("failed", "the system's program could not be started"),
    };
    ErrorBody::new(code, message).with_data(json!({ "reason": reason }))
}

/// The mode a file outside the added projects (or inside a project's `.git`) opens in by the rules of links, given
/// as the text named it and canonical; `None` for a secret place or a file that runs by itself, never opened that way.
fn link_mode(sup: &Supervisor, canonical: &Path, given: &Path) -> Option<FileMode> {
    let any = Facts {
        local: true,
        utf8: true,
        writable: true,
        requested_read: false,
    };
    let place = sup.place_for_page(canonical, given);
    match places::decide(Entry::Link, place, FileMode::Edit, &any) {
        Decision::Open { mode, .. } => Some(mode),
        Decision::Refused => None,
    }
}

/// Whether an `editor` click may open the file for the page: any file of an added project, another by the rules of
/// links. The companion reads nothing of a file it would not open (not even the first bytes of an image).
fn may_open(sup: &Supervisor, found: &Located) -> bool {
    found.place.is_some() || link_mode(sup, &found.canonical, &found.given).is_some()
}

/// The type of a file from its first bytes (`terminal::image`), read without following a symlink in its last name;
/// a file that cannot be read is another file.
fn sniff_head(path: &Path) -> Sniffed {
    let Ok(file) = crate::sys::open_read_nofollow(path) else {
        return Sniffed::Other;
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Sniffed::Other;
    }
    let mut head = Vec::with_capacity(image::HEAD_BYTES);
    match file.take(image::HEAD_BYTES as u64).read_to_end(&mut head) {
        Ok(_) => image::sniff(&head),
        Err(_) => Sniffed::Other,
    }
}

/// `unsupported-image`: an image Chrome does not show (`heic`, `tiff`), or a file no longer an image the page shows
/// (`other`).
fn unsupported_image(format: &'static str) -> ErrorBody {
    let message = match format {
        "heic" => "Chrome does not show HEIC images",
        "tiff" => "Chrome does not show TIFF images",
        _ => "the file is no longer an image the page shows",
    };
    ErrorBody::new(ErrorCode::UnsupportedImage, message).with_data(json!({ "format": format }))
}

/// What an `editor` click has to know of the file it opens, read with it on the click's thread.
enum Seen {
    /// The page may not open it: nothing of it was read.
    Shut,
    /// An image the page shows, and its size.
    Image(Option<u64>),
    /// An image it does not show.
    Unsupported(&'static str),
    /// Another file; outside the projects (and inside `.git`) its id, once read as text, or why it is not one.
    Other(Option<Result<(u64, u64), ErrorBody>>),
}

fn look_into(sup: &Supervisor, found: &Located) -> Seen {
    if !may_open(sup, found) {
        return Seen::Shut;
    }
    let path = &found.canonical;
    match sniff_head(path) {
        Sniffed::Image(_) => Seen::Image(std::fs::symlink_metadata(path).ok().map(|m| m.len())),
        Sniffed::Unsupported(format) => Seen::Unsupported(format),
        Sniffed::Other => {
            let outside = found.place.is_none();
            Seen::Other(outside.then(|| known(outside_text(sup, path))))
        }
    }
}

/// The id of a text file outside the projects, read as far as its checks need.
fn outside_text(sup: &Supervisor, path: &Path) -> Result<(u64, u64), ErrorBody> {
    read_text_bytes(
        path,
        sup.limits.max_text_bytes,
        sup.limits.binary_sniff_bytes,
    )
    .map_err(|e| match e.code {
        ErrorCode::TooLarge | ErrorCode::Binary => e,
        _ => {
            ask_why(path);
            no_such_path()
        }
    })?;
    let meta = path_worker::heard(std::fs::symlink_metadata(path))
        .filter(|m| m.file_type().is_file())
        .ok_or_else(no_such_path)?;
    Ok(crate::sys::file_id(path, &meta))
}

/// An `editor` click on a file whose first bytes are an image the page shows: kept open for the extension of the
/// connection (`terminal::images`), counted with the terminal's other openings; its id. `None` for any other file,
/// which opens in the editor (an SVG among them: it is text). HEIC and TIFF are `unsupported-image`, a file above
/// `limits.maxTerminalImageBytes` `too-large`, a file not opened that way `not-found` — nothing is kept for any.
fn editor_image(
    call: &Call,
    found: &Located,
    seen: Option<&Seen>,
) -> Result<Option<String>, ErrorBody> {
    let sup = &call.sup;
    if !may_open(&call.sup, found) {
        return Err(no_such_path());
    }
    let size = match seen.ok_or_else(no_such_path)? {
        Seen::Image(size) => size.ok_or_else(no_such_path)?,
        Seen::Unsupported(format) => return Err(unsupported_image(format)),
        Seen::Shut | Seen::Other(_) => return Ok(None),
    };
    let limit = sup.limits.max_terminal_image_bytes;
    if size > limit {
        return Err(too_large(size, limit));
    }
    let Some(origin) = call.conn.origin() else {
        return Err(ErrorBody::new(
            ErrorCode::NotFound,
            "the relay did not name this page's extension, so nothing can be opened for it",
        ));
    };
    count_click(call)?;
    let id = sup
        .terminal_images
        .keep(
            found.canonical.clone(),
            found.given.clone(),
            &origin,
            sup.clock.now_ms(),
            crate::config::new_image_id,
        )
        .map_err(|_| super::internal())?;
    Ok(Some(id))
}

/// The file an `editor` click opens outside the added projects (and inside a project's `.git`), by the rules of
/// links: never a secret place or a file that runs by itself (`not-found`, as for a missing file); a file already
/// open as it is; else a text file read-only, `via: terminal-page`. The checks come first; the open file is added
/// (or renewed) only once the opening is allowed.
fn outside_target<'a>(
    call: &'a Call,
    found: &Located,
    seen: Option<Seen>,
) -> Result<Box<dyn FnOnce() -> Result<Target, ErrorBody> + 'a>, ErrorBody> {
    let sup = &call.sup;
    let mode = link_mode(&call.sup, &found.canonical, &found.given).ok_or_else(no_such_path)?;
    sup.prune_open_files();
    if let Some(entry) = sup.open_files.at(&found.canonical) {
        return Ok(Box::new(move || Ok(Target::File(entry.id))));
    }
    let id = match seen {
        Some(Seen::Other(Some(read))) => read?,
        _ => return Err(no_such_path()),
    };
    let path = found.canonical.clone();
    Ok(Box::new(move || {
        let entry = sup.keep_open_file(FileEntry {
            id: String::new(),
            path,
            dev: id.0,
            ino: id.1,
            mode,
            reason: None,
            secret: false,
            executes: false,
            via: OpenedVia::TerminalPage,
            opened_ms: sup.clock.now_ms(),
        })?;
        Ok(Target::File(entry.id))
    }))
}

/// An `editor` click on a file that is not an image the page shows: an opening waiting for a page of the
/// connection's extension, at the line and column the text named; its token.
fn editor_token(call: &Call, found: &Located, seen: Option<Seen>) -> Result<String, ErrorBody> {
    let sup = &call.sup;
    let (line, column) = (found.line.map(|l| l - 1), found.column.map(|c| c - 1));
    let origin = call.conn.origin();
    if let Some(place) = &found.place {
        let target = Target::Project {
            id: place.project.clone(),
            rel: place.path.clone(),
        };
        sup.open_for_page(move || Ok(target), line, column, origin.as_deref())
    } else {
        let target = outside_target(call, found, seen)?;
        sup.open_for_page(target, line, column, origin.as_deref())
    }
}

/// `terminal.openPath`: what the person clicked in a session's output, resolved again: a file opens in the page's
/// editor (an added project's as its file, another read-only), is shown in the file manager, or is handed to the
/// system's default program; a folder is always shown in the file manager.
pub fn open_path(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalOpenPathParams =
        params_with_choices(raw, &[("action", &["editor", "reveal", "system"], false)])?;
    let sup = &call.sup;
    let editor = matches!(p.action, TerminalOpenAction::Editor);
    let base = p.base.as_deref();
    let (found, seen) = locate(
        call,
        &p.session,
        &p.text,
        base,
        Patience::Click,
        move |sup, found| {
            (editor && found.kind == TerminalPathKind::File).then(|| look_into(sup, found))
        },
    )?
    .map_err(too_late)?
    .map_err(|_| no_such_path())?;
    let in_project = found.place.is_some();
    let action = match (found.kind, p.action) {
        (TerminalPathKind::Folder, _) | (_, TerminalOpenAction::Reveal) => {
            TerminalOpenAction::Reveal
        }
        (TerminalPathKind::File, action) => action,
    };
    let opened = match action {
        TerminalOpenAction::Reveal => {
            count_click(call)?;
            sup.opener()
                .reveal(&found.canonical)
                .map_err(|why| unavailable(ErrorCode::RevealUnavailable, why))?;
            TerminalPathOpened::Reveal
        }
        TerminalOpenAction::System => {
            // The two refusals the companion has for an opening not by the person, in a project as outside.
            if sup.place_for_page(&found.canonical, &found.given) != Place::Plain {
                return Err(no_such_path());
            }
            count_click(call)?;
            sup.opener()
                .open_file(&found.canonical)
                .map_err(|why| unavailable(ErrorCode::OpenUnavailable, why))?;
            TerminalPathOpened::System
        }
        // Only a file is opened in the editor: a folder was shown above.
        TerminalOpenAction::Editor => match editor_image(call, &found, seen.as_ref())? {
            Some(image) => TerminalPathOpened::Image { image },
            None => TerminalPathOpened::Editor {
                token: editor_token(call, &found, seen)?,
            },
        },
    };
    if let Some(place) = &found.place {
        call.journal_project(&place.project);
    }
    let (action, kind) = (
        match action {
            TerminalOpenAction::Editor => "editor",
            TerminalOpenAction::Reveal => "reveal",
            TerminalOpenAction::System => "system",
        },
        match (&opened, found.kind) {
            (TerminalPathOpened::Image { .. }, _) => "image",
            (_, TerminalPathKind::File) => "file",
            (_, TerminalPathKind::Folder) => "folder",
        },
    );
    call.journal_detail(json!({
        "session": p.session,
        "action": action,
        "kind": kind,
        "inProject": in_project,
    }));
    to_value(&opened)
}

/// `terminal.openAddress`: an `http` or `https` address the person clicked, opened in the system's default browser
/// (the page opens a Chrome tab itself); at `watch` too (scope `terminal-watch`). The journal has its scheme, never the address or its host.
pub fn open_address(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalOpenAddressParams = params(raw)?;
    let sup = &call.sup;
    let scheme = links::address_scheme(&p.url, sup.limits.max_terminal_address_chars).ok_or_else(
        || {
            invalid_field(
                "url",
                "url is an http or https address with a host: 1 to limits.maxTerminalAddressChars characters, no \
                 control character and no space",
            )
        },
    )?;
    count_click(call)?;
    sup.opener()
        .open_address(&p.url)
        .map_err(|why| unavailable(ErrorCode::BrowserUnavailable, why))?;
    call.journal_detail(json!({ "scheme": scheme }));
    to_value(&TerminalAddressOpened { opened: true })
}

/// The media type the page is told for an image of `kind`.
fn media_type(kind: ImageKind) -> TerminalImageType {
    match kind {
        ImageKind::Png => TerminalImageType::Png,
        ImageKind::Jpeg => TerminalImageType::Jpeg,
        ImageKind::Gif => TerminalImageType::Gif,
        ImageKind::Webp => TerminalImageType::Webp,
        ImageKind::Avif => TerminalImageType::Avif,
        ImageKind::Bmp => TerminalImageType::Bmp,
        ImageKind::Ico => TerminalImageType::Ico,
    }
}

/// `terminal.readImage`: the bytes of an image `terminal.openPath` opened for this connection's extension, read
/// again from disk by every call (the view reloads it), under the rules it was opened by: no folder on its way has
/// become a symlink, its last name is not one (it is read without following it), its place still lets it open, it
/// is a regular file of at most `limits.maxTerminalImageBytes` and its first bytes are still an image the page
/// shows. Its last name, never its folders. No journal line when it answers; a refusal has the dispatcher's.
pub fn read_image(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalReadImageParams = params(raw)?;
    if !images::is_image_id(&p.image) {
        return Err(invalid_field(
            "image",
            "image is i_ and 10 base32 characters, as terminal.openPath gives it",
        ));
    }
    let sup = &call.sup;
    // One answer for an id never given, one forgotten and another extension's: an id tells nothing.
    let open = call
        .conn
        .origin()
        .and_then(|origin| sup.terminal_images.get(&p.image, &origin))
        .ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::NotFound,
                "no such image for this page: open it again from the terminal",
            )
        })?;
    let job_sup = Arc::clone(sup);
    let holder = sup.holder(&call.conn);
    let read = sup
        .image_workers
        .ask(&p.image, &*sup.clock, IMAGE_MS, move || {
            known(image_now(&job_sup, &holder, &open.canonical, &open.given))
        });
    sup.image_workers.let_go();
    let image = read.map_err(too_late)??;
    call.journal_skip();
    to_value(&image)
}

/// The image at `canonical`, opened as `given`, as it is on disk now (`terminal.readImage`).
fn image_now(
    sup: &Supervisor,
    holder: &Holder,
    opened: &Path,
    given: &Path,
) -> Result<TerminalImage, ErrorBody> {
    // From the path as it was named: the canonical one of a mapped drive is its share, which the person connected.
    let canonical = sup
        .local_paths()
        .resolve(given)
        .and_then(|there| path_worker::heard(devtab_companion_api::platform::canonicalize(there)))
        .filter(|c| *c == opened)
        .ok_or_else(no_such_path)?;
    let place = project_place(sup, holder, &canonical);
    if place.is_none() && link_mode(sup, &canonical, given).is_none() {
        return Err(no_such_path());
    }
    let limit = sup.limits.max_terminal_image_bytes;
    let meta = path_worker::heard(std::fs::symlink_metadata(&canonical))
        .filter(|m| m.file_type().is_file())
        .ok_or_else(no_such_path)?;
    if meta.len() > limit {
        return Err(too_large(meta.len(), limit));
    }
    let bytes = read_bytes(&canonical, limit).map_err(|_| {
        ask_why(&canonical);
        no_such_path()
    })?;
    let size = bytes.len() as u64;
    if size > limit {
        return Err(too_large(size, limit));
    }
    let media_type = match image::sniff(&bytes) {
        Sniffed::Image(kind) => media_type(kind),
        Sniffed::Unsupported(format) => return Err(unsupported_image(format)),
        Sniffed::Other => return Err(unsupported_image("other")),
    };
    let name = canonical
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    Ok(TerminalImage {
        name,
        media_type,
        size,
        mtime_ms: mtime_ms(&meta),
        place,
        data: base64::encode(&bytes),
    })
}

#[cfg(test)]
mod no_answer_tests {
    use super::*;
    use crate::terminal::path_worker::PathWorkers;
    use std::io;

    /// What a question tells that found no file, the disk having said `said`.
    fn not_found_after(said: io::ErrorKind) -> &'static str {
        let workers = PathWorkers::new(&Arc::default(), true);
        let clock = crate::clock::ManualClock::at(0);
        let answer = workers.ask("t_a", &clock, 1000, move || {
            path_worker::heard::<()>(Err(said.into()));
            known::<()>(Err(no_such_path()))
        });
        answer.unwrap().unwrap_err().code.as_str()
    }

    #[test]
    fn no_file_is_not_found_and_no_answer_is_not() {
        assert_eq!(not_found_after(io::ErrorKind::NotFound), "not-found");
        assert_eq!(
            not_found_after(io::ErrorKind::HostUnreachable),
            "rate-limited"
        );
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn the_media_type_is_the_kinds() {
        use ImageKind::{Avif, Bmp, Gif, Ico, Jpeg, Png, Webp};
        for kind in [Png, Jpeg, Gif, Webp, Avif, Bmp, Ico] {
            assert_eq!(
                serde_json::to_value(media_type(kind)).unwrap(),
                json!(kind.mime()),
                "{kind:?}"
            );
        }
    }
}
