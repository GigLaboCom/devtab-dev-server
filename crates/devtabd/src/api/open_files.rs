//! The methods of open files: `page.activity`, `openFile.pending`, `openFile.claim`, `openFile.list`,
//! `openFile.read`, `openFile.save`, `openFile.history`, `openFile.historyContent`, `openFile.restore`,
//! `openFile.forget` (see `crate::open_files` for the rules). The dispatcher finds the open file and checks its mode
//! before a handler runs (`Scope::File`, `Scope::EditFile`).
//!
//! A write, in this order (writing not paused, checked by the dispatcher first): its parameters; the write rate; one
//! write at a time; the file is still the one opened (else it falls to read-only, `not-editable: replaced`), its
//! mode, a local volume, the person may write it; UTF-8 text compared with the page's hash (`conflict`); room on
//! disk and in the store; a "before" copy in the companion's own store (`snapshots/<file id>/`); the new bytes into
//! a temporary file beside it, one more look, the rename; a line in the journal with counts and the mark `executes`
//! — never a path or a content.

use super::files::line_ending_of;
use super::{Call, internal, invalid_field, params, text_hash, to_value};
use crate::open_files::{
    FileEntry, NotReplaced, Target, encode_like, read_text_bytes, reason_name, replace, text_of,
    valid_token, writable,
};
use crate::snapshots::check_room;
use crate::snapshots::store::{Before, Point};
use crate::state::lock;
use crate::sys::MetadataExt as _;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    ClaimParams, Claimed, ClaimedFile, ClaimedProjectFile, ClaimedScratch, Empty, FileHistory,
    FileMode, FileParams, FilePointParams, FileRestoreParams, FileRestored, FileSaveParams,
    FileSaved, FileText, HistoryContent, HistoryPoint, NoParams, OpenFileSummary,
    PageActivityParams, PendingOpens, PointSource, ReadReason,
};
use serde_json::{Value, json};

/// `not-editable` with the reason the file is read-only.
pub fn not_editable(reason: Option<ReadReason>) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotEditable,
        "this open file is read-only for the page; nothing was written",
    )
    .with_data(json!({"reason": reason.map(reason_name)}))
}

fn conflict(current: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Conflict,
        "the file changed on disk since it was read; nothing was written",
    )
    .with_data(json!({"currentHash": current}))
}

fn no_point() -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, "no such point in this file's history")
}

fn check_hash(field: &str, hash: &str) -> Result<(), ErrorBody> {
    if hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(invalid_field(
            field,
            "a hash is 64 lowercase hexadecimal characters, as openFile.read gives it",
        ))
    }
}

pub(super) fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let s = meta.mtime() as f64 * 1000.0;
    s + f64::from(u32::try_from(meta.mtime_nsec() / 1_000_000).unwrap_or(0))
}

fn mtime_of(entry: &FileEntry) -> f64 {
    std::fs::symlink_metadata(&entry.path).map_or(0.0, |m| mtime_ms(&m))
}

/// A point of an open file's history: `f:<sha256>@<ms>` (`f:none@…` without content).
fn encode_point(p: &Point) -> String {
    format!("f:{}@{}", p.sha256.as_deref().unwrap_or("none"), p.time_ms)
}

fn decode_point(s: &str) -> Option<(String, u64)> {
    let (sha, ms) = s.strip_prefix("f:")?.split_once('@')?;
    let sha_ok = sha.len() == 64
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let ms_ok = !ms.is_empty() && ms.len() <= 16 && ms.bytes().all(|b| b.is_ascii_digit());
    if !(sha_ok && ms_ok) {
        return None;
    }
    Some((sha.to_owned(), ms.parse().ok()?))
}

fn summary(call: &Call, f: &FileEntry) -> OpenFileSummary {
    let (mode, reason) = call.sup.file_mode(f);
    OpenFileSummary {
        file: f.id.clone(),
        name: f.name(),
        display_path: call.sup.display(&f.path),
        mode,
        executes: f.executes,
        reason,
        via: f.via,
        opened_at: f.opened_ms,
    }
}

pub fn page_activity(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PageActivityParams = params(raw)?;
    let now = call.sup.clock.now_ms();
    *lock(&call.conn.activity) = Some(super::conn::Activity {
        visible: p.visible,
        focused_at: p.focused_at.min(now),
        reported_ms: now,
        scratch: p.opens.as_ref().is_some_and(|o| {
            o.iter()
                .any(|k| k == devtab_companion_api::methods::OPENS_SCRATCH)
        }),
    });
    if let Ok(profile) = call.sup.own_id(&call.conn) {
        call.sup.profile_seen(&profile, now, false);
    }
    // Reported often; not a line each time.
    call.journal_skip();
    to_value(&Empty {})
}

/// The method that brings the page's browser forward, offered where the browser is refused that ([`crate::sys::Opener`]).
pub const BRING_FORWARD: &str = "page.bringForward";

/// How long after an opening was made the browser of the page that claimed it may still come forward: later the person
/// may be busy with another program. (A browser that is started for the opening comes forward by itself.)
const FORWARD_WITHIN_MS: u64 = 5_000;

/// Once for an opening, and only for the connection that claimed it: a page cannot take the foreground by itself.
pub fn bring_forward(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let opened = lock(&call.conn.forward).take();
    let now = call.sup.clock.now_ms();
    if opened.is_none_or(|at| now.saturating_sub(at) >= FORWARD_WITHIN_MS) {
        return Err(ErrorBody::new(
            ErrorCode::NotFound,
            "this page claimed no opening a moment ago",
        ));
    }
    if !call.sup.opener().bring_forward(call.conn.relay) {
        tracing::info!("the system did not let the browser's window come forward");
    }
    to_value(&Empty {})
}

pub fn pending(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let holder = call.sup.holder(&call.conn);
    let scratches = call.conn.claims_scratches();
    to_value(&PendingOpens {
        tokens: call
            .sup
            .pending_opens(call.conn.origin().as_deref(), &|target| {
                (scratches || !matches!(target, Target::Scratch(_)))
                    && call.sup.sees_target(&holder, target)
            }),
    })
}

pub fn claim(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: ClaimParams = params(raw)?;
    if !valid_token(&p.token) {
        return Err(invalid_field(
            "token",
            "a token is 32 lowercase hexadecimal characters",
        ));
    }
    let sup = &call.sup;
    let holder = sup.holder(&call.conn);
    let pending = sup.claim_open(&p.token, call.conn.origin().as_deref(), &|target| {
        sup.sees_target(&holder, target)
    })?;
    *lock(&call.conn.forward) = (!pending.by_page).then_some(pending.created_ms);
    let gone = || ErrorBody::new(ErrorCode::NotFound, "the file is no longer open");
    let claimed = match pending.target {
        Target::File(id) => {
            let f = sup.open_file(&id).ok_or_else(gone)?;
            call.journal_file(&f.id);
            let s = summary(call, &f);
            Claimed::File(ClaimedFile {
                file: s.file,
                name: s.name,
                display_path: s.display_path,
                mode: s.mode,
                executes: s.executes,
                reason: s.reason,
                line: pending.line,
                column: pending.column,
            })
        }
        Target::Project { id, rel } => {
            let (root, class) = {
                let config = lock(&sup.config);
                let entry = config.project(&id).ok_or_else(gone)?;
                (
                    entry.root.clone(),
                    crate::policy::classes::effective(entry, &config.locations).class,
                )
            };
            // Joined part by part: `rel` is written with `/`, the path with the system's separator.
            let abs = rel.split('/').fold(root, |p, s| p.join(s));
            call.journal_detail(json!({"target": "project", "project": id}));
            Claimed::Project(ClaimedProjectFile {
                project: id,
                name: abs
                    .file_name()
                    .map_or_default(|n| n.to_string_lossy().into_owned()),
                display_path: sup.display(&abs),
                path: rel,
                class,
                line: pending.line,
                column: pending.column,
            })
        }
        Target::Scratch(id) => {
            let entry = sup.scratches.find(&id).map_err(|_| {
                ErrorBody::new(ErrorCode::NotFound, "the scratch is no longer there")
            })?;
            call.journal_detail(json!({"target": "scratch", "scratch": id}));
            Claimed::Scratch(ClaimedScratch {
                scratch: entry.summary,
            })
        }
    };
    to_value(&claimed)
}

pub fn list(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let NoParams {} = params(raw)?;
    let files: Vec<OpenFileSummary> = call
        .sup
        .open_file_list()
        .iter()
        .map(|f| summary(call, f))
        .collect();
    to_value(&files)
}

pub fn read(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let FileParams { .. } = params(raw)?;
    let f = call.file()?;
    let limits = &call.sup.limits;
    let bytes = read_text_bytes(&f.path, limits.max_text_bytes, limits.binary_sniff_bytes)?;
    let meta = std::fs::symlink_metadata(&f.path)
        .map_err(|_| ErrorBody::new(ErrorCode::NotFound, "the file is gone"))?;
    let (text, utf8) = text_of(&bytes);
    to_value(&FileText {
        hash: text_hash(&text),
        text,
        size: bytes.len() as u64,
        mtime_ms: mtime_ms(&meta),
        encoding: if utf8 { "utf-8" } else { "windows-1252" }.to_owned(),
        bom: utf8 && bytes.starts_with(b"\xEF\xBB\xBF"),
        line_ending: line_ending_of(&bytes, "utf-8"),
        large: false,
        secret: f.is_secret(&call.sup.secret_names()),
        protected: f.executes,
    })
}

/// The open file of a write, looked at again under the write lock: still the one opened, in mode `edit`, on a local
/// volume, writable by the person.
fn writable_entry(call: &Call) -> Result<FileEntry, ErrorBody> {
    let sup = &call.sup;
    let id = call.file()?.id.clone();
    let f = sup
        .open_file(&id)
        .ok_or_else(|| ErrorBody::new(ErrorCode::NotFound, "no such open file"))?;
    let (mode, reason) = sup.file_mode(&f);
    if mode == FileMode::Read {
        return Err(not_editable(reason));
    }
    if !crate::sys::is_local_volume(&f.path).unwrap_or(false) {
        return Err(not_editable(Some(ReadReason::Remote)));
    }
    let meta = std::fs::symlink_metadata(&f.path).map_err(|_| internal())?;
    if !writable(&f.path, &meta) {
        return Err(not_editable(Some(ReadReason::ReadOnlyFile)));
    }
    Ok(f)
}

/// The file's bytes now, which must be UTF-8 text to be written.
fn utf8_bytes(call: &Call, f: &FileEntry) -> Result<(Vec<u8>, String), ErrorBody> {
    let limits = &call.sup.limits;
    let bytes = read_text_bytes(&f.path, limits.max_text_bytes, limits.binary_sniff_bytes)?;
    let (text, utf8) = text_of(&bytes);
    if !utf8 {
        return Err(not_editable(Some(ReadReason::NotUtf8)));
    }
    Ok((bytes, text_hash(&text)))
}

fn admit(call: &Call, f: &FileEntry) -> Result<(), ErrorBody> {
    let folder = f.path.parent().unwrap_or(&f.path);
    check_room(
        &call.sup.snapshots,
        &call.sup.layout.root,
        folder,
        &call.sup.limits,
    )
}

/// Writes `new` over the file that held `expected` (whose text hash is `current`), and remembers the new file.
fn write_over(
    call: &Call,
    f: &FileEntry,
    expected: &[u8],
    new: &[u8],
    current: &str,
) -> Result<(), ErrorBody> {
    let sup = &call.sup;
    match replace(
        &f.path,
        (f.dev, f.ino),
        expected,
        new,
        sup.limits.max_text_bytes,
    ) {
        Ok((dev, ino)) => {
            sup.open_files.update(&f.id, |e| {
                e.dev = dev;
                e.ino = ino;
            });
            Ok(())
        }
        Err(NotReplaced::Changed) => Err(conflict(current)),
        Err(NotReplaced::Replaced) => {
            sup.demote_replaced(f);
            Err(not_editable(Some(ReadReason::Replaced)))
        }
        Err(NotReplaced::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(not_editable(Some(ReadReason::ReadOnlyFile)))
        }
        Err(NotReplaced::Io(_)) => {
            tracing::warn!("{}: the file could not be written", call.rule.name);
            Err(internal())
        }
    }
}

fn detail(call: &Call, f: &FileEntry, files: usize) {
    let mut d = json!({"files": files});
    if f.executes {
        d["executes"] = json!(true);
    }
    call.journal_detail(d);
}

fn store_failed(call: &Call) -> ErrorBody {
    tracing::warn!("{}: the copy before the write failed", call.rule.name);
    internal()
}

/// At most one write of a file per `limits.minSaveIntervalMs`.
fn check_interval(call: &Call, id: &str, now: u64) -> Result<(), ErrorBody> {
    let min = call.sup.limits.min_save_interval_ms;
    if let Some(last) = call.sup.sessions.last_write_ms(id, "") {
        let since = now.saturating_sub(last);
        if since < min {
            return Err(ErrorBody::new(
                ErrorCode::RateLimited,
                "this file was saved a moment ago; retry with the newest text shortly",
            )
            .with_data(json!({"retryAfterMs": min - since})));
        }
    }
    Ok(())
}

pub fn save(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: FileSaveParams = params(raw)?;
    check_hash("baseHash", &p.base_hash)?;
    let text = if p.text.contains('\r') {
        p.text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        p.text
    };
    let sup = &call.sup;
    if text.len() as u64 > sup.limits.max_text_bytes {
        return Err(super::files::too_large(
            text.len() as u64,
            sup.limits.max_text_bytes,
        ));
    }
    sup.writes.take()?;
    let _one = lock(&sup.write_lock);
    let f = writable_entry(call)?;
    let now = sup.clock.now_ms();
    sup.journal_ended_sessions();
    check_interval(call, &f.id, now)?;
    let (bytes, current) = utf8_bytes(call, &f)?;
    if current != p.base_hash {
        return Err(conflict(&current));
    }
    admit(call, &f)?;
    let new_hash = text_hash(&text);
    if new_hash == current {
        detail(call, &f, 0);
        return to_value(&FileSaved {
            hash: current,
            mtime_ms: mtime_of(&f),
        });
    }
    let session_ms = sup.limits.edit_session_ms;
    if sup
        .sessions
        .needs_copy(&f.id, "", &current, now, session_ms)
    {
        sup.snapshots
            .record(
                &f.id,
                "",
                "Before save",
                "openFile.save",
                &Before::Bytes(&bytes),
                now,
            )
            .map_err(|_| store_failed(call))?;
    }
    write_over(call, &f, &bytes, &encode_like(&text, &bytes), &current)?;
    sup.sessions
        .wrote(&f.id, "", &new_hash, now, session_ms, false);
    detail(call, &f, 1);
    to_value(&FileSaved {
        hash: new_hash,
        mtime_ms: mtime_of(&f),
    })
}

/// The companion's copies of an open file, newest first.
fn points(call: &Call, f: &FileEntry) -> Vec<Point> {
    let mut points = call.sup.snapshots.points(&f.id);
    points.sort_by(|a, b| b.time_ms.cmp(&a.time_ms).then(a.point.cmp(&b.point)));
    points
}

pub fn history(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let FileParams { .. } = params(raw)?;
    let f = call.file()?;
    let points = points(call, f)
        .iter()
        .map(|p| HistoryPoint {
            point: encode_point(p),
            label: p.label.clone(),
            source: PointSource::Companion,
            size: p.size.unwrap_or(0),
            time_ms: p.time_ms,
            content: p.sha256.is_some(),
            group: None,
            old_path: None,
        })
        .collect();
    to_value(&FileHistory { points })
}

/// The bytes of a point of the open file's history (`not-found` for one it does not have, or one without content).
fn point_bytes(call: &Call, f: &FileEntry, point: &str) -> Result<(String, Vec<u8>), ErrorBody> {
    let (sha, ms) = decode_point(point).ok_or_else(no_point)?;
    call.sup
        .snapshots
        .find(&f.id, Some(&sha), ms, "")
        .ok_or_else(no_point)?;
    let bytes = call
        .sup
        .snapshots
        .content(&f.id, &sha)
        .map_err(|_| no_point())?;
    let max = call.sup.limits.max_text_bytes;
    if bytes.len() as u64 > max {
        return Err(super::files::too_large(bytes.len() as u64, max));
    }
    Ok((sha, bytes))
}

pub fn history_content(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: FilePointParams = params(raw)?;
    let f = call.file()?;
    let (_, bytes) = point_bytes(call, f, &p.point)?;
    to_value(&HistoryContent {
        text: text_of(&bytes).0,
        secret: f.is_secret(&call.sup.secret_names()),
    })
}

pub fn restore(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: FileRestoreParams = params(raw)?;
    check_hash("currentHash", &p.current_hash)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let _one = lock(&sup.write_lock);
    let f = writable_entry(call)?;
    let (_, content) = point_bytes(call, &f, &p.point)?;
    let sniffed = usize::try_from(sup.limits.binary_sniff_bytes).unwrap_or(usize::MAX);
    if content.iter().take(sniffed).any(|&b| b == 0) || !text_of(&content).1 {
        return Err(not_editable(Some(ReadReason::NotUtf8)));
    }
    let (bytes, current) = utf8_bytes(call, &f)?;
    if current != p.current_hash {
        return Err(conflict(&current));
    }
    admit(call, &f)?;
    let now = sup.clock.now_ms();
    let before = sup
        .snapshots
        .record(
            &f.id,
            "",
            "Before restore",
            "openFile.restore",
            &Before::Bytes(&bytes),
            now,
        )
        .map_err(|_| store_failed(call))?;
    write_over(call, &f, &bytes, &content, &current)?;
    sup.sessions.forget(&f.id, "");
    detail(call, &f, 1);
    to_value(&FileRestored {
        restored: p.point,
        before: encode_point(&before),
        hash: text_hash(&text_of(&content).0),
    })
}

pub fn forget(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let FileParams { .. } = params(raw)?;
    let id = call.file()?.id.clone();
    call.sup
        .forget_open_files("browser", "page", |f| f.id == id);
    // `forget_open_files` wrote the line.
    call.journal_skip();
    to_value(&Empty {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_round_trip_and_nothing_else_decodes() {
        let p = Point {
            point: String::new(),
            time_ms: 42,
            path: String::new(),
            label: "Before save".into(),
            method: "openFile.save".into(),
            kind: "file".into(),
            sha256: Some("a".repeat(64)),
            size: Some(1),
            group: None,
        };
        let s = encode_point(&p);
        assert_eq!(s, format!("f:{}@42", "a".repeat(64)));
        assert_eq!(decode_point(&s), Some(("a".repeat(64), 42)));
        for bad in [
            "c:aaaa@1:00".to_owned(),
            "f:none@1".to_owned(),
            format!("f:{}@", "a".repeat(64)),
            format!("f:{}@x", "a".repeat(64)),
            format!("f:{}@1", "A".repeat(64)),
        ] {
            assert_eq!(decode_point(&bad), None, "{bad}");
        }
    }
}
