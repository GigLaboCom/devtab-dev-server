//! The writes of files (§4.6, §5.4, §5.5, §7.3, §8.6а): `file.save`, `file.create`, `folder.create`,
//! `file.rename`, `file.delete`. Only in a writable project (the dispatcher answers `not-mine` before anything
//! else, then `paused` while writing is paused). Every write, in this order: its parameters; the write rate; one write at a time; the write policy on
//! every path it names (`policy::write`); room on disk and in the store of copies; a "before" copy; the server's
//! commands; the check after the write (S20); a line in the journal with counts and the rule that marks a file
//! as running code — never a path or a content.
//!
//! The server writes (`doc_save` keeps the file's encoding, byte order mark and line ends — the companion turns
//! `EditorConfig` off for it, see `setup::server_settings`; a new or empty file gets the line ends
//! `crate::line_ends` decides, D60); the supervisor never writes into a project itself. It
//! does not delete through the server either: `file.delete` goes to the Trash through `policy::delete`, or nowhere.

use super::files::{binary, read_bytes, too_large};
use super::{Call, internal, invalid_field, params, text_hash, to_value};
use crate::policy::delete::{DeletePolicy, trash_unavailable};
use crate::policy::write::{
    Existing, FolderScan, Kind, New, WriteRules, exists, read_only_refused, written_inside,
};
use crate::snapshots::check_room;
use crate::snapshots::store::{BEFORE_RENAME, Before, JournalTurn, Rename};
use crate::snapshots::wrote::Wrote;
use crate::state::{ProjectCtx, lock};
use crate::sys::MetadataExt as _;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    CreateParams, Created, DeleteParams, Deleted, PathParams, RenameParams, SaveParams, SaveReason,
    Saved, Written,
};
use devtab_server_client::commands::LineEnding;
use devtab_server_client::types::{DocumentInfo, Probe};
use devtab_server_client::{AbsPath, Command, ServerError};
use serde_json::{Value, json};

fn conflict(current: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Conflict,
        "the file changed on disk since it was read; nothing was written",
    )
    .with_data(json!({"currentHash": current}))
}

fn not_encodable(encoding: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotEncodable,
        "the text has characters the file's encoding cannot hold; nothing was written",
    )
    .with_data(json!({"encoding": encoding}))
}

fn not_a_file() -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, "no such file in the project")
}

pub fn store_failed(call: &Call) -> ErrorBody {
    tracing::warn!("{}: the copy before the write failed", call.rule.name);
    internal()
}

/// The check after a write failed (S20): the journal says so (without the path), the page gets `internal`.
pub fn written_outside(call: &Call) -> ErrorBody {
    tracing::warn!(
        "{}: after the write, the path no longer resolves inside the project",
        call.rule.name
    );
    call.journal_detail(json!({"check": "after-write"}));
    internal()
}

fn exists_error(e: &ServerError) -> Option<ErrorBody> {
    matches!(e, ServerError::Ide { kind, .. } if kind == "alreadyExists").then(exists)
}

/// `\r\n` and `\r` read as `\n` (the API's texts have `\n` line ends; the file keeps its own).
fn normalise(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

fn check_text_size(call: &Call, text: &str) -> Result<(), ErrorBody> {
    let limit = call.sup.limits.max_text_bytes;
    if text.len() as u64 > limit {
        return Err(too_large(text.len() as u64, limit));
    }
    Ok(())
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
            "a hash is 64 lowercase hexadecimal characters, as file.read gives it",
        ))
    }
}

pub fn rules<'a>(call: &'a Call, project: &'a ProjectCtx) -> WriteRules<'a> {
    WriteRules {
        root: &project.root,
        limits: &call.sup.limits,
        hooks_path: super::projects::hooks_path_in_project(&project.root),
        secrets: call.sup.secret_names(),
    }
}

fn mtime_ms(abs: &AbsPath) -> f64 {
    std::fs::metadata(abs.as_path()).map_or(0.0, |m| {
        #[allow(clippy::cast_precision_loss)]
        let s = m.mtime() as f64 * 1000.0;
        s + f64::from(u32::try_from(m.mtime_nsec() / 1_000_000).unwrap_or(0))
    })
}

/// Room on disk and in the store, and the write rate, before anything is written.
pub fn admit(call: &Call, project: &ProjectCtx) -> Result<(), ErrorBody> {
    check_room(
        &call.sup.snapshots,
        &call.sup.layout.root,
        &project.root,
        &call.sup.limits,
    )
}

/// Tells the history what a write left, before its guard (`Watching::page_writes`) is dropped: with the companion's
/// own watching, a point "Saved" of a written file and the index (`snapshots::wrote`).
fn told(call: &Call, project: &ProjectCtx, what: Wrote<'_>) {
    call.sup.history.wrote(&call.sup, &project.id, what);
}

/// The journal's detail of a write: how many files, and the rule that marks one as running code.
fn detail(call: &Call, files: usize, protected: Option<&str>) {
    let mut d = json!({"files": files});
    if let Some(rule) = protected {
        d["protected"] = json!(rule);
    }
    call.journal_detail(d);
}

/// An open document of the server, closed when dropped (an unsaved edit is dropped with it).
struct OpenDoc<'a> {
    call: &'a Call,
    info: DocumentInfo,
}

impl<'a> OpenDoc<'a> {
    fn open(call: &'a Call, abs: &AbsPath) -> Result<Self, ErrorBody> {
        let info = super::files::open_doc(call, abs)?;
        Ok(Self { call, info })
    }

    /// Replaces the whole text and writes the file.
    fn replace_and_save(
        &self,
        text: &str,
        before_save: impl FnOnce() -> Result<(), ErrorBody>,
    ) -> Result<(), ErrorBody> {
        if self.info.read_only {
            return Err(read_only_refused());
        }
        let old_len =
            u32::try_from(self.info.text.encode_utf16().count()).map_err(|_| internal())?;
        self.call.invoke_mapping(
            &Command::DocEdit {
                doc: self.info.id,
                base_version: self.info.version,
                old_len,
                text: text.to_owned(),
            },
            |e| match e {
                ServerError::Ide { kind, .. } if kind == "outOfSync" => {
                    Some(conflict(&text_hash(&self.info.text)))
                }
                ServerError::Ide { kind, .. } if kind == "permissionDenied" => {
                    Some(read_only_refused())
                }
                _ => None,
            },
        )?;
        before_save()?;
        let encoding = self.info.encoding.clone();
        self.call
            .invoke_mapping(&Command::DocSave { doc: self.info.id }, |e| match e {
                ServerError::Ide { kind, message }
                    if kind == "invalidInput" && message.contains("not representable") =>
                {
                    Some(not_encodable(&encoding))
                }
                ServerError::Ide { kind, .. } if kind == "permissionDenied" => {
                    Some(read_only_refused())
                }
                _ => None,
            })?;
        Ok(())
    }
}

impl OpenDoc<'_> {
    /// Tells the server the line ends the save of this new or empty document writes (`crate::line_ends`, D60), when
    /// they are not the ones it opened it with.
    fn set_line_ends(&self, ends: LineEnding) -> Result<(), ErrorBody> {
        if LineEnding::from_server(&self.info.line_ending) == Some(ends) {
            return Ok(());
        }
        self.call
            .invoke(&Command::DocSetLineEnding {
                doc: self.info.id,
                line_ending: ends,
            })
            .map(drop)
    }
}

impl Drop for OpenDoc<'_> {
    fn drop(&mut self) {
        let _ = self.call.invoke(&Command::DocClose { doc: self.info.id });
    }
}

/// Writes `text` over an existing file through the server's document layer — the file keeps its encoding, byte
/// order mark and line ends — if the file still holds `expected` (else `conflict`, nothing written); then checks the
/// write landed inside the project (S20). `git.rollback` writes HEAD's text this way.
pub fn write_text_over(
    call: &Call,
    project: &ProjectCtx,
    target: &Existing,
    expected: &[u8],
    text: &str,
) -> Result<(), ErrorBody> {
    let limit = call.sup.limits.max_text_bytes;
    let doc = OpenDoc::open(call, &target.abs)?;
    if doc.info.read_only {
        return Err(read_only_refused());
    }
    let current = text_hash(&doc.info.text);
    let _writing = call
        .sup
        .history
        .watch()
        .page_writes(&project.id, &target.rel);
    doc.replace_and_save(text, || {
        let last = read_bytes(target.abs.as_path(), limit)?;
        let same_file = std::fs::symlink_metadata(target.abs.as_path()).is_ok_and(|m| {
            m.file_type().is_file() && crate::sys::file_id(target.abs.as_path(), &m) == target.id
        });
        if last == expected && same_file {
            Ok(())
        } else {
            Err(conflict(&current))
        }
    })?;
    drop(doc);
    if !written_inside(&project.root, &target.abs, Kind::File) {
        return Err(written_outside(call));
    }
    told(
        call,
        project,
        Wrote::File {
            rel: &target.rel,
            method: call.rule.name,
        },
    );
    call.sup.sessions.forget(&project.id, &target.rel);
    Ok(())
}

fn check_session(session: Option<&String>) -> Result<(), ErrorBody> {
    if let Some(session) = session
        && (session.is_empty()
            || session.chars().count() > 128
            || session.chars().any(char::is_control))
    {
        return Err(invalid_field(
            "session",
            "a session is 1 to 128 characters without control characters",
        ));
    }
    Ok(())
}

/// At most one `file.save` of a file per `limits.minSaveIntervalMs`.
fn check_interval(call: &Call, project: &str, rel: &str, now: u64) -> Result<(), ErrorBody> {
    let min = call.sup.limits.min_save_interval_ms;
    if let Some(last) = call.sup.sessions.last_write_ms(project, rel) {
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

/// The bytes of a text file within the limit: `too-large` above it, `binary` with a NUL near the start.
fn text_bytes(call: &Call, abs: &AbsPath) -> Result<Vec<u8>, ErrorBody> {
    let limit = call.sup.limits.max_text_bytes;
    let bytes = read_bytes(abs.as_path(), limit)?;
    if bytes.len() as u64 > limit {
        return Err(too_large(bytes.len() as u64, limit));
    }
    let sniffed = usize::try_from(call.sup.limits.binary_sniff_bytes).unwrap_or(usize::MAX);
    if bytes.iter().take(sniffed).any(|&b| b == 0) {
        return Err(binary(bytes.len() as u64));
    }
    Ok(bytes)
}

/// `file.save`: the text of a file, if the file on disk is still the version `baseHash` names.
#[allow(clippy::too_many_lines)] // the save's checks, in their order
pub fn save(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: SaveParams = params(raw)?;
    check_hash("baseHash", &p.base_hash)?;
    check_session(p.session.as_ref())?;
    let text = normalise(&p.text);
    check_text_size(call, &text)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _one = lock(&sup.write_lock);
    let target = rules(call, project).existing(&p.path)?;
    if target.kind != Kind::File {
        return Err(not_a_file());
    }
    let now = sup.clock.now_ms();
    sup.journal_ended_sessions();
    check_interval(call, &project.id, &target.rel, now)?;
    admit(call, project)?;
    let limit = sup.limits.max_text_bytes;
    let bytes = text_bytes(call, &target.abs)?;
    let probe: Probe = call.invoke_as(&Command::FsProbe {
        path: target.abs.clone(),
    })?;
    if probe.binary {
        return Err(binary(probe.size));
    }
    let doc = OpenDoc::open(call, &target.abs)?;
    let current = text_hash(&doc.info.text);
    if current != p.base_hash {
        return Err(conflict(&current));
    }
    if doc.info.read_only {
        return Err(read_only_refused());
    }
    // The bytes the copy keeps, read after the server opened the file: a change in between is a conflict.
    let before = read_bytes(target.abs.as_path(), limit)?;
    if before != bytes {
        return Err(conflict(&current));
    }
    let new_hash = text_hash(&text);
    if new_hash == current {
        detail(call, 0, target.protected.as_deref());
        return to_value(&Saved {
            hash: current,
            mtime_ms: mtime_ms(&target.abs),
            protected: target.protected,
        });
    }
    let session_ms = sup.limits.edit_session_ms;
    if sup
        .sessions
        .needs_copy(&project.id, &target.rel, &current, now, session_ms)
    {
        let label = if p.session.is_some() || p.reason == Some(SaveReason::Auto) {
            "Before edit"
        } else {
            "Before save"
        };
        sup.snapshots
            .record(
                &project.id,
                &target.rel,
                label,
                "file.save",
                &Before::Bytes(&before),
                now,
            )
            .map_err(|_| store_failed(call))?;
    }
    // An empty file has no line ends of its own: it gets those of a new file (D60).
    let new_ends = before
        .is_empty()
        .then(|| crate::line_ends::for_new_file(sup, project, target.abs.as_path(), &target.rel).0);
    let _writing = sup.history.watch().page_writes(&project.id, &target.rel);
    doc.replace_and_save(&text, || {
        // The last look before the server writes: the file is still what was compared and copied, still a plain
        // file. What changes after this look and before the server's rename is the remaining race (§10.3, п. 6).
        let last = read_bytes(target.abs.as_path(), limit)?;
        let same_file = std::fs::symlink_metadata(target.abs.as_path()).is_ok_and(|m| {
            m.file_type().is_file() && crate::sys::file_id(target.abs.as_path(), &m) == target.id
        });
        if last == before && same_file {
            new_ends.map_or(Ok(()), |ends| doc.set_line_ends(ends))
        } else {
            Err(conflict(&current))
        }
    })?;
    drop(doc);
    if !written_inside(&project.root, &target.abs, Kind::File) {
        return Err(written_outside(call));
    }
    told(
        call,
        project,
        Wrote::File {
            rel: &target.rel,
            method: call.rule.name,
        },
    );
    let turn = sup.sessions.wrote(
        &project.id,
        &target.rel,
        &new_hash,
        now,
        session_ms,
        p.reason == Some(SaveReason::Auto),
    );
    detail(call, 1, target.protected.as_deref());
    if turn == JournalTurn::Counted && target.protected.is_none() {
        call.journal_skip();
    }
    to_value(&Saved {
        hash: new_hash,
        mtime_ms: mtime_ms(&target.abs),
        protected: target.protected,
    })
}

/// `file.create`: a new file (missing folders on the way created) with a text.
pub fn create(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: CreateParams = params(raw)?;
    let text = normalise(&p.text);
    check_text_size(call, &text)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _one = lock(&sup.write_lock);
    let target = rules(call, project).new_path(&p.path, true)?;
    if target.existing.is_some() {
        return Err(exists());
    }
    admit(call, project)?;
    let now = sup.clock.now_ms();
    sup.snapshots
        .record(
            &project.id,
            &target.rel,
            "Before create",
            "file.create",
            &Before::Nothing,
            now,
        )
        .map_err(|_| store_failed(call))?;
    let _writing = sup.history.watch().page_writes(&project.id, &target.rel);
    call.invoke_mapping(
        &Command::FsCreateFile {
            path: target.abs.clone(),
        },
        exists_error,
    )?;
    if !written_inside(&project.root, &target.abs, Kind::File) {
        return Err(written_outside(call));
    }
    if !text.is_empty() {
        let (ends, _) =
            crate::line_ends::for_new_file(sup, project, target.abs.as_path(), &target.rel);
        let doc = OpenDoc::open(call, &target.abs)?;
        if !doc.info.text.is_empty() {
            return Err(conflict(&text_hash(&doc.info.text)));
        }
        doc.replace_and_save(&text, || doc.set_line_ends(ends))?;
        drop(doc);
        if !written_inside(&project.root, &target.abs, Kind::File) {
            return Err(written_outside(call));
        }
    }
    told(
        call,
        project,
        Wrote::File {
            rel: &target.rel,
            method: call.rule.name,
        },
    );
    let hash = text_hash(&text);
    sup.sessions.wrote(
        &project.id,
        &target.rel,
        &hash,
        now,
        sup.limits.edit_session_ms,
        false,
    );
    detail(call, 1, target.protected.as_deref());
    to_value(&Created {
        hash,
        protected: target.protected,
    })
}

/// What `history.restore` writes: a text with `\n` line ends (a point of the server or a commit), or the bytes
/// of one of the companion's copies.
pub enum RestoreText {
    Text(String),
    Copy(Vec<u8>),
}

/// The text of a version for a document in `encoding`: a copy that is not UTF-8 is `windows-1252` text and can only
/// go back into a `windows-1252` file (`not-encodable` otherwise: nothing is written with guessed characters).
fn restore_text(what: &RestoreText, encoding: &str) -> Result<String, ErrorBody> {
    match what {
        RestoreText::Text(t) => Ok(normalise(t)),
        RestoreText::Copy(bytes) => {
            let (text, utf8) = super::history::copy_text(bytes);
            if utf8 || encoding.eq_ignore_ascii_case("windows-1252") {
                Ok(text)
            } else {
                Err(ErrorBody::new(
                    ErrorCode::NotEncodable,
                    "this version is not UTF-8 text and the file's encoding is not windows-1252; nothing was \
                     written",
                )
                .with_data(json!({"encoding": encoding})))
            }
        }
    }
}

/// `history.restore` over an existing file: the file must still hold the text `current_hash` names (else
/// `conflict`); a copy "Before restore" of its bytes is always kept; then the whole text is replaced through the
/// server's document layer (the file keeps its encoding, byte order mark and line ends), with the same last look
/// before the write and check after it as `file.save`. Returns the new text's hash and the copy's point.
pub fn restore_over(
    call: &Call,
    project: &ProjectCtx,
    target: &Existing,
    current_hash: Option<&str>,
    what: &RestoreText,
) -> Result<(String, String), ErrorBody> {
    let sup = &call.sup;
    if target.kind != Kind::File {
        return Err(not_a_file());
    }
    admit(call, project)?;
    let limit = sup.limits.max_text_bytes;
    let bytes = text_bytes(call, &target.abs)?;
    let probe: Probe = call.invoke_as(&Command::FsProbe {
        path: target.abs.clone(),
    })?;
    if probe.binary {
        return Err(binary(probe.size));
    }
    let doc = OpenDoc::open(call, &target.abs)?;
    let current = text_hash(&doc.info.text);
    if current_hash != Some(current.as_str()) {
        return Err(conflict(&current));
    }
    if doc.info.read_only {
        return Err(read_only_refused());
    }
    let before = read_bytes(target.abs.as_path(), limit)?;
    if before != bytes {
        return Err(conflict(&current));
    }
    let text = restore_text(what, &doc.info.encoding)?;
    let point = sup
        .snapshots
        .record(
            &project.id,
            &target.rel,
            "Before restore",
            "history.restore",
            &Before::Bytes(&before),
            sup.clock.now_ms(),
        )
        .map_err(|_| store_failed(call))?;
    let before_point = super::history::Point::of_copy(&point).encode();
    let new_hash = text_hash(&text);
    let _writing = sup.history.watch().page_writes(&project.id, &target.rel);
    if new_hash != current {
        doc.replace_and_save(&text, || {
            let last = read_bytes(target.abs.as_path(), limit)?;
            let same_file = std::fs::symlink_metadata(target.abs.as_path()).is_ok_and(|m| {
                m.file_type().is_file()
                    && crate::sys::file_id(target.abs.as_path(), &m) == target.id
            });
            if last == before && same_file {
                Ok(())
            } else {
                Err(conflict(&current))
            }
        })?;
    }
    drop(doc);
    if !written_inside(&project.root, &target.abs, Kind::File) {
        return Err(written_outside(call));
    }
    // Written only when the text differs: a restore of what is there changes nothing on disk.
    if new_hash != current {
        told(
            call,
            project,
            Wrote::File {
                rel: &target.rel,
                method: call.rule.name,
            },
        );
    }
    sup.sessions.forget(&project.id, &target.rel);
    detail(call, 1, target.protected.as_deref());
    Ok((new_hash, before_point))
}

/// `history.restore` of a file that is gone: created again with its folders (UTF-8, the line ends of new files, as
/// `file.create`), then given the version's text. Returns the new text's hash.
pub fn restore_new(
    call: &Call,
    project: &ProjectCtx,
    target: &New,
    what: &RestoreText,
) -> Result<String, ErrorBody> {
    let sup = &call.sup;
    admit(call, project)?;
    let text = restore_text(what, "utf-8")?;
    check_text_size(call, &text)?;
    let _writing = sup.history.watch().page_writes(&project.id, &target.rel);
    call.invoke_mapping(
        &Command::FsCreateFile {
            path: target.abs.clone(),
        },
        exists_error,
    )?;
    if !written_inside(&project.root, &target.abs, Kind::File) {
        return Err(written_outside(call));
    }
    if !text.is_empty() {
        let (ends, _) =
            crate::line_ends::for_new_file(sup, project, target.abs.as_path(), &target.rel);
        let doc = OpenDoc::open(call, &target.abs)?;
        if !doc.info.text.is_empty() {
            return Err(conflict(&text_hash(&doc.info.text)));
        }
        doc.replace_and_save(&text, || doc.set_line_ends(ends))?;
        drop(doc);
        if !written_inside(&project.root, &target.abs, Kind::File) {
            return Err(written_outside(call));
        }
    }
    told(
        call,
        project,
        Wrote::File {
            rel: &target.rel,
            method: call.rule.name,
        },
    );
    sup.sessions.forget(&project.id, &target.rel);
    detail(call, 1, target.protected.as_deref());
    Ok(text_hash(&text))
}

/// `folder.create`: a new folder (and missing folders on the way).
pub fn create_folder(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PathParams = params(raw)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _one = lock(&sup.write_lock);
    let target = rules(call, project).new_path(&p.path, false)?;
    if target.existing.is_some() {
        return Err(exists());
    }
    admit(call, project)?;
    sup.snapshots
        .record(
            &project.id,
            &target.rel,
            "Before create",
            "folder.create",
            &Before::Nothing,
            sup.clock.now_ms(),
        )
        .map_err(|_| store_failed(call))?;
    call.invoke_mapping(
        &Command::FsCreateDir {
            path: target.abs.clone(),
        },
        exists_error,
    )?;
    if !written_inside(&project.root, &target.abs, Kind::Folder) {
        return Err(written_outside(call));
    }
    detail(call, 0, target.protected.as_deref());
    to_value(&Written {
        protected: target.protected,
    })
}

/// What is kept of a file before it is renamed or deleted: its bytes, unless binary or above the text limit.
fn file_before(call: &Call, abs: &AbsPath) -> Result<(Vec<u8>, bool), ErrorBody> {
    let limit = call.sup.limits.max_text_bytes;
    let bytes = read_bytes(abs.as_path(), limit)?;
    let sniffed = usize::try_from(call.sup.limits.binary_sniff_bytes).unwrap_or(usize::MAX);
    let kept = bytes.len() as u64 <= limit && !bytes.iter().take(sniffed).any(|&b| b == 0);
    Ok((bytes, kept))
}

/// Keeps a "before" copy of an existing file (its bytes, unless binary or above the text limit).
pub fn record_file(
    call: &Call,
    project: &ProjectCtx,
    rel: &str,
    abs: &AbsPath,
    label: &str,
    now: u64,
) -> Result<(), ErrorBody> {
    record_file_in(call, project, rel, abs, label, now, None).map(|_| ())
}

/// [`record_file`] as a point of the action `group` (D77); whether the copy kept the file's content.
pub fn record_file_in(
    call: &Call,
    project: &ProjectCtx,
    rel: &str,
    abs: &AbsPath,
    label: &str,
    now: u64,
    group: Option<&str>,
) -> Result<bool, ErrorBody> {
    let (bytes, kept) = file_before(call, abs)?;
    let size = std::fs::symlink_metadata(abs.as_path()).map_or(0, |m| m.len());
    let before = if kept {
        Before::Bytes(&bytes)
    } else {
        Before::NotKept { size }
    };
    call.sup
        .snapshots
        .record_in(&project.id, rel, label, call.rule.name, &before, now, group)
        .map(|_| kept)
        .map_err(|_| store_failed(call))
}

/// `file.rename`: a file or folder to another path inside the project; both paths through the write policy.
pub fn rename(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: RenameParams = params(raw)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _one = lock(&sup.write_lock);
    let rules = rules(call, project);
    let from = rules.existing(&p.from)?;
    let scan = match from.kind {
        Kind::Folder => Some(rules.scan_folder(&from)?),
        Kind::File => None,
    };
    let to = rules.new_path(&p.to, from.kind == Kind::File)?;
    if to.existing.is_some_and(|id| id != from.id) {
        return Err(exists());
    }
    if from.kind == Kind::Folder && to.abs.as_path().starts_with(from.abs.as_path()) {
        return Err(ErrorBody::new(
            ErrorCode::InvalidPath,
            "a folder cannot be moved into itself",
        ));
    }
    admit(call, project)?;
    let now = sup.clock.now_ms();
    match from.kind {
        Kind::File => record_file(call, project, &from.rel, &from.abs, BEFORE_RENAME, now)?,
        Kind::Folder => {
            sup.snapshots
                .record(
                    &project.id,
                    &from.rel,
                    BEFORE_RENAME,
                    "file.rename",
                    &Before::Folder,
                    now,
                )
                .map_err(|_| store_failed(call))?;
        }
    }
    let watch = sup.history.watch();
    let _writing = (
        watch.page_writes(&project.id, &from.rel),
        watch.page_writes(&project.id, &to.rel),
    );
    call.invoke_mapping(
        &Command::FsRename {
            from: from.abs.clone(),
            to: to.abs.clone(),
        },
        exists_error,
    )?;
    if !written_inside(&project.root, &to.abs, from.kind) {
        return Err(written_outside(call));
    }
    if from.rel != to.rel {
        keep_rename(call, project, &from, &to, scan.as_ref(), now);
        told(
            call,
            project,
            Wrote::Renamed {
                from: &from.rel,
                to: &to.rel,
            },
        );
    }
    sup.sessions.forget(&project.id, &from.rel);
    sup.encodings.forget_under(from.abs.as_path());
    let protected = to
        .protected
        .or(from.protected.clone())
        .or(scan.as_ref().and_then(|s| s.protected.clone()));
    let files = scan.as_ref().map_or(1, |s| s.files.len());
    detail(call, files, protected.as_deref());
    to_value(&Written { protected })
}

/// Keeps the link of a rename that happened, with the time of its copy "Before rename" (its anchor): the history of
/// `to` goes on with the points of `from`. A link that cannot be kept leaves the rename done and the page told so —
/// the history just does not go on across it.
fn keep_rename(
    call: &Call,
    project: &ProjectCtx,
    from: &Existing,
    to: &New,
    scan: Option<&FolderScan>,
    now: u64,
) {
    let inside = |rel: &String| {
        rel.strip_prefix(&from.rel)
            .and_then(|r| r.strip_prefix('/'))
            .map(str::to_owned)
    };
    let (kind, files, symlinks) = match scan {
        Some(scan) => (
            "folder",
            scan.regular.iter().filter_map(inside).collect(),
            scan.symlinks.iter().filter_map(inside).collect(),
        ),
        None => ("file", Vec::new(), Vec::new()),
    };
    let link = Rename {
        time_ms: now,
        from: from.rel.clone(),
        to: to.rel.clone(),
        kind: kind.to_owned(),
        method: call.rule.name.to_owned(),
        files,
    };
    if call
        .sup
        .history
        .renamed(&call.sup, &project.id, &link, &symlinks)
        .is_err()
    {
        tracing::warn!("file.rename: the rename could not be kept in the history");
    }
}

/// `file.delete`: to the Trash through the deletion policy, or nothing (`trash-unavailable`).
pub fn delete(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: DeleteParams = params(raw)?;
    if let Some(hash) = &p.base_hash {
        check_hash("baseHash", hash)?;
    }
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _one = lock(&sup.write_lock);
    let rules = rules(call, project);
    let target: Existing = rules.existing(&p.path)?;
    let scan = match target.kind {
        Kind::Folder => Some(rules.scan_folder(&target)?),
        Kind::File => None,
    };
    if let (Some(base), Kind::File) = (&p.base_hash, target.kind) {
        let current = match super::files::read_disk(call, &target.abs)? {
            super::files::Disk::Text(t) => text_hash(&t.text),
            super::files::Disk::Binary { .. } => String::new(),
        };
        if &current != base {
            return Err(conflict(&current));
        }
    }
    let Some(trash) = sup.trash() else {
        return Err(trash_unavailable());
    };
    let policy = DeletePolicy::from_config(&lock(&sup.config).delete).ok_or_else(internal)?;
    admit(call, project)?;
    let now = sup.clock.now_ms();
    // A folder's copies are one group of the history (D77), with a time of its own; a file's copy is a point alone.
    let group = scan.as_ref().map(|_| {
        (
            format!("Before deleting the folder {}", target.rel),
            sup.snapshots.begin_group(&project.id, now),
        )
    });
    let (time, in_group) = match &group {
        Some((name, time)) => (*time, Some(name.as_str())),
        None => (now, None),
    };
    let files: Vec<(String, AbsPath)> = match &scan {
        None => vec![(target.rel.clone(), target.abs.clone())],
        Some(scan) => scan
            .files
            .iter()
            .filter_map(|rel| {
                let abs = AbsPath::new(project.root.join(rel))?;
                Some((rel.clone(), abs))
            })
            .collect(),
    };
    for (rel, abs) in &files {
        let regular =
            std::fs::symlink_metadata(abs.as_path()).is_ok_and(|m| m.file_type().is_file());
        if regular {
            record_file_in(call, project, rel, abs, "Before delete", time, in_group)?;
        }
    }
    if scan.is_some() {
        sup.snapshots
            .record_in(
                &project.id,
                &target.rel,
                "Before delete",
                "file.delete",
                &Before::Folder,
                time,
                in_group,
            )
            .map_err(|_| store_failed(call))?;
    }
    let _writing = sup.history.watch().page_writes(&project.id, &target.rel);
    policy.delete(Some(trash.as_ref()), target.abs.as_path())?;
    if std::fs::symlink_metadata(target.abs.as_path()).is_ok() {
        tracing::warn!("file.delete: the Trash answered, but the path is still there");
        return Err(internal());
    }
    told(call, project, Wrote::Deleted { rel: &target.rel });
    sup.sessions.forget(&project.id, &target.rel);
    sup.encodings.forget_under(target.abs.as_path());
    let protected = target
        .protected
        .clone()
        .or(scan.as_ref().and_then(|s| s.protected.clone()));
    detail(call, files.len(), protected.as_deref());
    let (group, group_time_ms) = group.map_or((None, None), |(g, t)| (Some(g), Some(t)));
    to_value(&Deleted {
        trashed: true,
        files: u32::try_from(files.len()).unwrap_or(u32::MAX),
        group,
        group_time_ms,
    })
}
