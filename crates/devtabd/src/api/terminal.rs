//! The terminal's methods (`terminal.*`, D79): the page watches and types into the companion's own sessions
//! (`crate::terminal`), as far as the terminal's position allows. The dispatcher checks the peer and the position
//! before any handler here (`api::refused_by_terminal`); a handler checks the parameters, builds every value the
//! sessions take from its own types (a folder only after the policy of paths), and answers without a path. No
//! server command, ever. At `allow` the page may also ask about a path it read in a session's output and open what
//! the person clicked there (`resolve_path`, `open_path`; an address with `open_address` at `watch` too, as a click
//! on a link in other terminals): the companion takes the text apart
//! (`terminal::paths`), finds the path itself and hands it to the editor, the file manager, the system's default
//! program or browser (`sys::Opener`) — never a shell.

use super::{Call, invalid_field, params, to_value};
use crate::open_files::{Counted, FileEntry, Target, read_text_bytes};
use crate::policy::paths::{self, not_found};
use crate::policy::places::{self, Decision, Entry, Facts, Place};
use crate::state::lock;
use crate::sys::Unavailable;
use crate::terminal::paths as links;
use crate::terminal::pty::PtyStage;
use crate::terminal::shell::Background;
use crate::terminal::switch::SetBy;
use crate::terminal::{AttachPart, AttachStep, EndReason, SessionLine, Start, TermError};
use devtab_companion_api::admin::TerminalPosition;
use devtab_companion_api::base64;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    AttachEndReason, Empty, FileMode, NoParams, OpenedVia, SessionOrigin, SessionState,
    TerminalAckParams, TerminalAddressOpened, TerminalAttachEnd, TerminalAttachParams,
    TerminalAttachPart, TerminalBackground, TerminalEndParams, TerminalInputParams,
    TerminalOpenAction, TerminalOpenAddressParams, TerminalOpenParams, TerminalOpenPathParams,
    TerminalOpened, TerminalPathFound, TerminalPathKind, TerminalPathMissing,
    TerminalPathMissingReason, TerminalPathOpened, TerminalPathPlace, TerminalPathResolved,
    TerminalPositionSet, TerminalResizeParams, TerminalResized, TerminalResolvePathParams,
    TerminalSession, TerminalSessionEnded, TerminalSetPositionParams, TerminalStart, TerminalState,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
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

/// The text the page read in a session's output, taken apart and looked up on disk (`terminal.resolvePath`, and
/// again for `terminal.openPath`: the companion does not take the page's word for it). `session-gone` when there
/// is no such session; a text out of the rules is `invalid-params` (`text`).
fn locate(
    call: &Call,
    session: &str,
    text: &str,
) -> Result<Result<Located, TerminalPathMissingReason>, ErrorBody> {
    let sup = &call.sup;
    if !links::text_allowed(text, sup.limits.max_terminal_path_chars) {
        return Err(invalid_field(
            "text",
            "text is 1 to limits.maxTerminalPathChars characters, no control character",
        ));
    }
    let folder = sup.terminals.folder_of(session).map_err(term_error)?;
    let Some(parsed) = links::parse_path_text(text) else {
        return Ok(Err(TerminalPathMissingReason::Missing));
    };
    let home = sup.terminals.home();
    let Some(given) = links::locate(&parsed.path, &home, folder.as_deref()) else {
        return Ok(Err(TerminalPathMissingReason::NoDirectory));
    };
    let Ok(canonical) = devtab_companion_api::platform::canonicalize(&given) else {
        return Ok(Err(TerminalPathMissingReason::Missing));
    };
    let kind = match std::fs::symlink_metadata(&canonical) {
        Ok(m) if m.is_file() => TerminalPathKind::File,
        Ok(m) if m.is_dir() => TerminalPathKind::Folder,
        // A device, a socket, a pipe: none of these is opened or shown.
        _ => return Ok(Err(TerminalPathMissingReason::Missing)),
    };
    let place = project_place(call, &canonical);
    Ok(Ok(Located {
        given,
        canonical,
        kind,
        line: parsed.line,
        column: parsed.column,
        place,
    }))
}

/// The added project whose root holds `canonical` (the deepest one) and the path inside it, by the companion's
/// path rules: nothing inside `.git`, nothing not written in UTF-8.
fn project_place(call: &Call, canonical: &Path) -> Option<TerminalPathPlace> {
    let (project, root) = {
        let config = lock(&call.sup.config);
        config
            .projects
            .iter()
            .filter(|p| canonical.starts_with(&p.root))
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
    let answer = match locate(call, &p.session, &p.text)? {
        Ok(found) => TerminalPathResolved::Found(TerminalPathFound {
            found: true,
            kind: found.kind,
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

/// The file an `editor` click opens outside the added projects (and inside a project's `.git`), by the rules of
/// links: never a secret place or a file that runs by itself (`not-found`, as for a missing file); a file already
/// open as it is; else a text file read-only, `via: terminal-page`. The checks come first; the open file is added
/// (or renewed) only once the opening is allowed.
fn outside_target<'a>(
    call: &'a Call,
    found: &Located,
) -> Result<Box<dyn FnOnce() -> Result<Target, ErrorBody> + 'a>, ErrorBody> {
    let sup = &call.sup;
    let any = Facts {
        local: true,
        utf8: true,
        writable: true,
        requested_read: false,
    };
    let place = sup.place_for_page(&found.canonical, &found.given);
    let Decision::Open { mode, .. } = places::decide(Entry::Link, place, FileMode::Edit, &any)
    else {
        return Err(no_such_path());
    };
    sup.prune_open_files();
    if let Some(entry) = sup.open_files.at(&found.canonical) {
        return Ok(Box::new(move || Ok(Target::File(entry.id))));
    }
    read_text_bytes(
        &found.canonical,
        sup.limits.max_text_bytes,
        sup.limits.binary_sniff_bytes,
    )
    .map_err(|e| match e.code {
        ErrorCode::TooLarge | ErrorCode::Binary => e,
        _ => no_such_path(),
    })?;
    let meta = std::fs::symlink_metadata(&found.canonical)
        .ok()
        .filter(|m| m.file_type().is_file())
        .ok_or_else(no_such_path)?;
    let id = crate::sys::file_id(&found.canonical, &meta);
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

/// `terminal.openPath`: what the person clicked in a session's output, resolved again: a file opens in the page's
/// editor (an added project's as its file, another read-only), is shown in the file manager, or is handed to the
/// system's default program; a folder is always shown in the file manager.
pub fn open_path(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: TerminalOpenPathParams =
        params_with_choices(raw, &[("action", &["editor", "reveal", "system"], false)])?;
    let sup = &call.sup;
    let found = locate(call, &p.session, &p.text)?.map_err(|_| no_such_path())?;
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
        TerminalOpenAction::Editor => {
            let (line, column) = (found.line.map(|l| l - 1), found.column.map(|c| c - 1));
            let origin = call.conn.origin();
            let token = if let Some(place) = &found.place {
                let target = Target::Project {
                    id: place.project.clone(),
                    rel: place.path.clone(),
                };
                sup.open_for_page(move || Ok(target), line, column, origin.as_deref())?
            } else {
                let target = outside_target(call, &found)?;
                sup.open_for_page(target, line, column, origin.as_deref())?
            };
            TerminalPathOpened::Editor { token }
        }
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
        match found.kind {
            TerminalPathKind::File => "file",
            TerminalPathKind::Folder => "folder",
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
