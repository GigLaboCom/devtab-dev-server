//! The git writes (§4.6, §6): `git.commit`, `git.rollback`, `git.undoCommit`, and `git.messages` (a read). Only in a
//! writable project (the dispatcher answers `not-mine` first); the server stays restricted and the supervisor runs
//! the person's own git (`crate::git`). In every method, in this order: the parameters; the write rate; the
//! project's single git turn; the paths through the policy; what the page saw (`expect`) against the repository and
//! the disk (`stale-selection`); then git. The journal gets counts, the commit's id and whether hooks were skipped
//! — never a path, a message, an output or an identity (§5.7). A commit made and a commit undone leave a mark of the
//! companion's own in the project's history (`history::mark_operation`); a rollback's copies are a group instead.

use super::conn::Cancel;
use super::files::{Disk, read_bytes, read_disk};
use super::files_write::{admit, record_file_in, rules, store_failed, write_text_over};
use super::git_read::{disk_bytes_hash, disk_text_hash, status_entries};
use super::history::{SystemMark, mark_operation};
use super::{Call, internal, invalid_field, params, text_hash, to_value};
use crate::git::commit::{Plan, Run};
use crate::git::errors::SKIPPED_BY_NO_VERIFY;
use crate::git::patch::{self, PatchError, Range};
use crate::git::rollback::{self as rb, State};
use crate::git::{GitError, operation_in_progress};
use crate::policy::paths::{self, RelPath};
use crate::policy::write::Kind;
use crate::snapshots::store::Before;
use crate::state::{ProjectCtx, lock};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{
    CommitMessages, CommitOutput, CommitParams, CommitResult, ExpectedFile, ProjectParams,
    RollbackParams, RolledBack, UndoParams, UndoneCommit,
};
use devtab_server_client::Command;
use devtab_server_client::commands::Rev;
use devtab_server_client::types::LineHunk;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::PoisonError;
use std::time::Duration;

/// The group of the history the copies of a rollback go into (D77).
pub const ROLLBACK_GROUP: &str = "Before discarding changes";

fn stale(paths: Vec<String>) -> ErrorBody {
    let paths = Value::Array(paths.into_iter().map(Value::String).collect());
    ErrorBody::new(
        ErrorCode::StaleSelection,
        "the repository or a file changed since the page showed it; nothing was done. Read the status again",
    )
    .with_data(json!({"paths": paths}))
}

fn hunks_unsupported(reason: &str, path: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::HunksUnsupported,
        "hunks cannot be chosen in this file; commit it whole",
    )
    .with_data(json!({"reason": reason, "path": path}))
}

fn git_error(call: &Call, e: &GitError) -> ErrorBody {
    tracing::warn!(
        "{}: git failed ({})",
        call.rule.name,
        match e {
            GitError::Start => "not started".to_owned(),
            GitError::Failed(o) => format!("exit {:?}", o.code),
        }
    );
    ErrorBody::new(
        ErrorCode::Internal,
        "git could not do this in the project; nothing was changed. Try it in a terminal",
    )
}

fn check_sha(field: &str, sha: &str) -> Result<(), ErrorBody> {
    let ok = (sha.len() == 40 || sha.len() == 64)
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if ok {
        Ok(())
    } else {
        Err(invalid_field(
            field,
            "a commit id is 40 or 64 lowercase hexadecimal characters, as git.status gives it",
        ))
    }
}

fn check_hash(field: &str, hash: Option<&String>) -> Result<(), ErrorBody> {
    if let Some(h) = hash
        && !(h.len() == 64
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Err(invalid_field(
            field,
            "a hash is 64 lowercase hexadecimal characters, as git.status gives it",
        ));
    }
    Ok(())
}

/// Makes the page's `cancel` reach this call.
fn cancellable(call: &Call) {
    call.conn
        .cancels
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            call.id,
            Cancel {
                flag: call.cancel.clone(),
                server: None,
            },
        );
}

/// A path of a git write: the text rules, no `.git` segment, the folders on the way canonical inside the root.
/// The leaf is kept as named (a symlink is committed as a symlink, never followed). Returns the path relative to
/// the root as git takes it, and its `lstat` (`None` when nothing is there).
fn git_path(
    call: &Call,
    project: &ProjectCtx,
    raw: &str,
) -> Result<(String, Option<std::fs::Metadata>), ErrorBody> {
    let rel: RelPath = paths::parse(raw, &call.sup.limits)?;
    if rel.is_root() {
        return Err(ErrorBody::new(
            ErrorCode::InvalidPath,
            "the project's root is not a file",
        ));
    }
    let leaf = rel.leaf().ok_or_else(paths::not_found)?;
    let segments = rel.segments();
    let parent_rel = if segments.len() == 1 {
        String::new()
    } else {
        let parent = paths::parse(&segments[..segments.len() - 1].join("/"), &call.sup.limits)?;
        paths::resolve(&project.root, &parent)?.canonical_rel
    };
    let path = if parent_rel.is_empty() {
        leaf.to_owned()
    } else {
        format!("{parent_rel}/{leaf}")
    };
    let meta = std::fs::symlink_metadata(project.root.join(&path)).ok();
    Ok((path, meta))
}

/// The paths of `expect.files` that do not match the disk now.
fn stale_files(
    call: &Call,
    project: &ProjectCtx,
    checked: &[(String, &ExpectedFile)],
) -> Vec<String> {
    checked
        .iter()
        .filter(|(path, e)| {
            let text = disk_text_hash(call, &project.root, path);
            let bytes = if text.is_none() {
                disk_bytes_hash(&project.root, path, &call.sup.limits)
            } else {
                None
            };
            text != e.disk_hash || (e.disk_hash.is_none() && bytes != e.disk_bytes_hash)
        })
        .map(|(path, _)| path.clone())
        .collect()
}

/// The expected entry of every path, or `invalid-params`.
fn expected_for<'a>(files: &'a [ExpectedFile], raw: &str) -> Result<&'a ExpectedFile, ErrorBody> {
    files.iter().find(|e| e.path == raw).ok_or_else(|| {
        invalid_field(
            "expect",
            "every checked path needs its entry in expect.files (diskHash from git.status)",
        )
    })
}

/// Turns output bytes into text frames for the page (whole words, credentials replaced, the home folder written
/// `~`: `git::redact`), at most `limit` bytes in all.
struct Streamer<'a> {
    call: &'a Call,
    redact: crate::git::redact::Stream,
    sent: u64,
    limit: u64,
    told_cut: bool,
}

impl Streamer<'_> {
    fn push(&mut self, bytes: &[u8]) {
        let text = self.redact.push(bytes);
        self.give(text);
    }

    fn finish(&mut self) {
        let text = self.redact.finish();
        self.give(text);
    }

    fn give(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        if self.sent >= self.limit {
            if !self.told_cut {
                self.told_cut = true;
                self.send("\n[… more output was not streamed]\n".to_owned());
            }
            return;
        }
        self.sent += text.len() as u64;
        self.send(text);
    }

    fn send(&self, text: String) {
        if let Ok(data) = serde_json::to_value(CommitOutput { text }) {
            self.call.stream(data);
        }
    }
}

/// The hunk ranges the page saw (`git.hunks`, the server's `vcs_line_hunks`).
fn ranges(call: &Call, project: &ProjectCtx, path: &str) -> Result<Vec<Range>, ErrorBody> {
    let abs =
        devtab_server_client::AbsPath::new(project.root.join(path)).ok_or_else(paths::not_found)?;
    let hunks: Vec<LineHunk> = call.invoke_as(&Command::VcsLineHunks { path: abs })?;
    Ok(hunks
        .into_iter()
        .map(|h| Range {
            old_start: h.old_start,
            old_lines: h.old_lines,
            start: h.start,
            lines: h.lines,
        })
        .collect())
}

/// `git.commit`.
// One straight sequence of checks, then the commit.
#[allow(clippy::too_many_lines)]
pub fn commit(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: CommitParams = params(raw)?;
    let sup = &call.sup;
    let limits = &sup.limits;
    if p.message.trim().is_empty()
        || p.message.contains('\0')
        || p.message.len() as u64 > limits.max_text_bytes
    {
        return Err(invalid_field(
            "message",
            "a commit message is not empty, has no NUL and is within the text limit",
        ));
    }
    if p.selection.is_empty() {
        return Err(ErrorBody::new(
            ErrorCode::NothingSelected,
            "nothing is checked; nothing was committed",
        ));
    }
    if p.selection.len() as u64 > limits.max_git_paths {
        return Err(invalid_field("selection", "too many paths for one commit"));
    }
    if let Some(head) = &p.expect.head_sha {
        check_sha("expect", head)?;
    }
    for e in &p.expect.files {
        check_hash("expect", e.disk_hash.as_ref())?;
        check_hash("expect", e.disk_bytes_hash.as_ref())?;
    }
    let mut seen = BTreeSet::new();
    for s in &p.selection {
        if !seen.insert(s.path.clone()) {
            return Err(invalid_field("selection", "a path is checked twice"));
        }
        if s.chunks.as_ref().is_some_and(Vec::is_empty) {
            return Err(invalid_field(
                "selection",
                "chunks, when present, names at least one hunk",
            ));
        }
    }
    sup.writes.take()?;
    let project = call.project()?;
    cancellable(call);
    let _turn = sup.git_turn(&project.id)?;
    // The paths, and what the page saw of each.
    let mut checked: Vec<Checked<'_>> = Vec::new();
    for s in &p.selection {
        let (path, meta) = git_path(call, project, &s.path)?;
        let expected = expected_for(&p.expect.files, &s.path)?;
        checked.push((path, expected, s.chunks.as_ref(), meta));
    }
    let (git, composed) = sup.git_for(project)?;
    let git_dir = git.git_dir().map_err(|e| git_error(call, &e))?;
    if let Some(op) = operation_in_progress(&git_dir) {
        return Err(ErrorBody::new(
            ErrorCode::OperationInProgress,
            format!("a {op} is in progress in this repository; finish it in a terminal. Nothing was committed"),
        )
        .with_data(json!({"operation": op})));
    }
    let head = git.head().map_err(|e| git_error(call, &e))?;
    if head != p.expect.head_sha {
        return Err(stale(Vec::new()));
    }
    let pairs: Vec<(String, &ExpectedFile)> =
        checked.iter().map(|(p, e, _, _)| (p.clone(), *e)).collect();
    let changed = stale_files(call, project, &pairs);
    if !changed.is_empty() {
        return Err(stale(changed));
    }
    // The server's status: conflicts and renames.
    let status = status_entries(call)?;
    let entry_of = |path: &str| {
        status
            .iter()
            .find(|e| paths::server_path_to_rel(&project.root, &e.path).as_deref() == Some(path))
    };
    let mut plan = Plan {
        head: head.clone(),
        message: p.message.clone(),
        run_hooks: p.run_hooks,
        ..Plan::default()
    };
    for (path, _, chunks, meta) in &checked {
        let entry = entry_of(path);
        let conflicted = entry.is_some_and(|e| {
            e.unstaged.as_deref() == Some("conflicted") || e.staged.as_deref() == Some("conflicted")
        });
        if conflicted {
            return Err(hunks_unsupported("conflicted", path));
        }
        let renamed_from = entry
            .and_then(|e| e.renamed_from.as_deref())
            .and_then(|r| paths::server_path_to_rel(&project.root, r));
        let Some(chunks) = chunks else {
            plan.whole.push(path.clone());
            if let Some(from) = renamed_from
                && !plan.whole.contains(&from)
            {
                plan.whole.push(from);
            }
            continue;
        };
        if renamed_from.is_some() {
            return Err(hunks_unsupported("renamed", path));
        }
        let Some(meta) = meta else {
            return Err(hunks_unsupported("deleted", path));
        };
        if meta.is_dir() {
            return Err(hunks_unsupported("submodule", path));
        }
        if !meta.file_type().is_file() {
            return Err(hunks_unsupported("not-a-file", path));
        }
        let head_entry = match &head {
            Some(h) => {
                crate::git::tempindex::tree_entry(&git, h, path).map_err(|e| git_error(call, &e))?
            }
            None => None,
        };
        let abs = devtab_server_client::AbsPath::new(project.root.join(path))
            .ok_or_else(paths::not_found)?;
        let disk_text = match read_disk(call, &abs) {
            Ok(Disk::Text(t)) => t,
            Ok(Disk::Binary { .. }) => return Err(hunks_unsupported("binary", path)),
            Err(e) if e.code == ErrorCode::TooLarge => {
                return Err(hunks_unsupported("too-large", path));
            }
            Err(e) => return Err(e),
        };
        if !disk_text.encoding.eq_ignore_ascii_case("utf-8") {
            return Err(hunks_unsupported("not-utf8", path));
        }
        let hunks = ranges(call, project, path)?;
        let chosen: Vec<usize> = chunks.iter().map(|&c| c as usize).collect();
        if chosen.iter().any(|&c| c >= hunks.len()) {
            return Err(invalid_field(
                "selection",
                "a chunk index is not a hunk of the file (git.hunks)",
            ));
        }
        let Some(head_entry) = head_entry else {
            // A new file: all of it, or not by hunks.
            if (0..hunks.len()).all(|i| chosen.contains(&i)) {
                plan.whole.push(path.clone());
                continue;
            }
            return Err(hunks_unsupported("new-file", path));
        };
        match head_entry.mode.as_str() {
            "160000" => return Err(hunks_unsupported("submodule", path)),
            "120000" => return Err(hunks_unsupported("not-a-file", path)),
            _ => {}
        }
        let old =
            crate::git::tempindex::blob(&git, &head_entry.oid).map_err(|e| git_error(call, &e))?;
        let new = read_bytes(abs.as_path(), limits.max_text_bytes)?;
        // The bytes read must be the version the page saw (the text hash was compared above).
        if disk_text_hash(call, &project.root, path).as_deref()
            != Some(text_hash(&disk_text.text).as_str())
        {
            return Err(stale(vec![path.clone()]));
        }
        let patch = patch::build(path, &old, &new, &hunks, &chosen).map_err(|e| match e {
            PatchError::LineEnds => hunks_unsupported("line-ends", path),
            PatchError::BadHunk | PatchError::Nothing => invalid_field(
                "selection",
                "a chunk index is not a hunk of the file (git.hunks)",
            ),
        })?;
        plan.patches.push((path.clone(), patch));
    }
    let hooks_skipped: Vec<String> = if p.run_hooks {
        Vec::new()
    } else {
        git.commit_hooks()
            .into_iter()
            .filter(|h| SKIPPED_BY_NO_VERIFY.contains(&h.as_str()))
            .collect()
    };
    let home = crate::git::redact::Home::new(&sup.layout.home);
    let mut streamer = Streamer {
        call,
        redact: crate::git::redact::Stream::new(home.clone()),
        sent: 0,
        limit: limits.max_hook_stream_bytes,
        told_cut: false,
    };
    let run = Run {
        temp_dir: &sup.layout.git_run(),
        limit: Duration::from_millis(limits.commit_timeout_ms),
        cancel: Some(&call.cancel),
        output_limit: limits.max_hook_output_bytes,
        captured_ms: composed.captured_ms,
        home: &home,
    };
    let result = crate::git::commit::commit(&git, &plan, &run, &mut |b| streamer.push(b));
    streamer.finish();
    let detail_files = plan.whole.len() + plan.patches.len();
    let committed = match result {
        Ok(c) => c,
        Err(e) => {
            call.journal_detail(json!({"files": detail_files, "runHooks": p.run_hooks}));
            return Err(e);
        }
    };
    if sup
        .messages
        .remember(&project.id, p.message.trim())
        .is_err()
    {
        tracing::warn!("git.commit: the message history could not be written");
    }
    call.journal_detail(json!({
        "files": committed.paths.len(),
        "sha": committed.sha,
        "runHooks": p.run_hooks,
        "hooksSkipped": !hooks_skipped.is_empty(),
        "indexKept": committed.index_kept.len(),
    }));
    let branch = crate::upstream::current_branch(&project.root);
    mark_operation(call, project, &SystemMark::commit(&committed.sha, branch));
    to_value(&CommitResult {
        sha: committed.sha,
        hook_changed_commit: committed.hook_changed_commit,
        changed_after: committed.changed_after,
        index_kept: committed.index_kept,
        hooks_skipped,
    })
}

/// A checked path of a commit: as git takes it, what the page saw, its chosen hunks, its `lstat`.
type Checked<'a> = (
    String,
    &'a ExpectedFile,
    Option<&'a Vec<u32>>,
    Option<std::fs::Metadata>,
);

/// One path of a rollback, checked and classified before anything is written.
struct Planned {
    path: String,
    state: State,
    meta: Option<std::fs::Metadata>,
}

/// `git.rollback`.
#[allow(clippy::too_many_lines)]
pub fn rollback(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: RollbackParams = params(raw)?;
    let sup = &call.sup;
    if p.paths.is_empty() {
        return Err(ErrorBody::new(
            ErrorCode::NothingSelected,
            "no file is chosen; nothing was rolled back",
        ));
    }
    if p.paths.len() as u64 > sup.limits.max_git_paths {
        return Err(invalid_field("paths", "too many paths for one rollback"));
    }
    for e in &p.expect.files {
        check_hash("expect", e.disk_hash.as_ref())?;
        check_hash("expect", e.disk_bytes_hash.as_ref())?;
    }
    let mut seen = BTreeSet::new();
    if p.paths.iter().any(|x| !seen.insert(x.clone())) {
        return Err(invalid_field("paths", "a path is named twice"));
    }
    sup.writes.take()?;
    let project = call.project()?;
    let _turn = sup.git_turn(&project.id)?;
    let _one = lock(&sup.write_lock);
    let write_rules = rules(call, project);
    let (git, _) = sup.git_for(project)?;
    let head = git.head().map_err(|e| git_error(call, &e))?;
    // Every check first: nothing is written unless every path may be.
    let mut planned: Vec<Planned> = Vec::new();
    let mut pairs: Vec<(String, &ExpectedFile)> = Vec::new();
    for raw_path in &p.paths {
        let (path, meta) = git_path(call, project, raw_path)?;
        let expected = expected_for(&p.expect.files, raw_path)?;
        // The write policy: an existing entry as a write target, a missing one as a path to create.
        if meta.is_some() {
            let target = write_rules.existing(&path)?;
            if target.kind == Kind::Folder {
                return Err(ErrorBody::new(
                    ErrorCode::NotFound,
                    "a rollback takes files, not folders",
                ));
            }
        } else {
            write_rules.new_path(&path, true)?;
        }
        let state = rb::state(&git, head.as_deref(), &path, meta.is_some())
            .map_err(|e| git_error(call, &e))?;
        if let State::Changed(e) | State::Deleted(e) = &state {
            match e.mode.as_str() {
                "160000" => {
                    return Err(ErrorBody::new(
                        ErrorCode::ProtectedPath,
                        "a submodule is not rolled back here; use a terminal",
                    )
                    .with_data(json!({"rule": "submodule"})));
                }
                "120000" => return Err(crate::policy::write::symlink_refused()),
                _ => {}
            }
        }
        pairs.push((path.clone(), expected));
        planned.push(Planned { path, state, meta });
    }
    let changed = stale_files(call, project, &pairs);
    if !changed.is_empty() {
        return Err(stale(changed));
    }
    let deletes: Vec<&Planned> = planned
        .iter()
        .filter(|x| p.delete_added && x.state == State::Added)
        .collect();
    let trash = if deletes.is_empty() {
        None
    } else {
        Some(
            sup.trash()
                .ok_or_else(crate::policy::delete::trash_unavailable)?,
        )
    };
    let mut via_git: Vec<&Planned> = Vec::new();
    for x in &planned {
        let restore_by_git = match &x.state {
            State::Deleted(_) => true,
            State::Changed(_) => !matches!(
                read_disk(
                    call,
                    &devtab_server_client::AbsPath::new(project.root.join(&x.path))
                        .ok_or_else(paths::not_found)?
                ),
                Ok(Disk::Text(_))
            ),
            _ => false,
        };
        if restore_by_git {
            if rb::filter_set(&git, &x.path).map_err(|e| git_error(call, &e))? {
                return Err(ErrorBody::new(
                    ErrorCode::ProtectedPath,
                    "restoring this file would run a filter of the repository; roll it back in a terminal",
                )
                .with_data(json!({"rule": "git-filter"})));
            }
            via_git.push(x);
        }
    }
    admit(call, project)?;
    // The copies are one group of the history (D77), with a time of its own.
    let now = sup.snapshots.begin_group(&project.id, sup.clock.now_ms());
    let mut rolled_back = Vec::new();
    let mut trashed = Vec::new();
    let head_sha = head.clone().unwrap_or_default();
    for x in &planned {
        let abs = devtab_server_client::AbsPath::new(project.root.join(&x.path))
            .ok_or_else(paths::not_found)?;
        if x.meta.as_ref().is_some_and(|m| m.file_type().is_file()) {
            record_file_in(
                call,
                project,
                &x.path,
                &abs,
                "Before rollback",
                now,
                Some(ROLLBACK_GROUP),
            )?;
        } else {
            sup.snapshots
                .record_in(
                    &project.id,
                    &x.path,
                    "Before rollback",
                    "git.rollback",
                    &Before::Nothing,
                    now,
                    Some(ROLLBACK_GROUP),
                )
                .map_err(|_| store_failed(call))?;
        }
        let by_git = via_git.iter().any(|v| v.path == x.path);
        match &x.state {
            State::Changed(_) if !by_git => {
                let head_text: Option<String> = match call.invoke(&Command::VcsFileAt {
                    path: abs.clone(),
                    rev: Rev::Head,
                })? {
                    Value::String(t) => Some(t),
                    _ => None,
                };
                let head_text = head_text.ok_or_else(internal)?;
                let before = read_bytes(abs.as_path(), sup.limits.max_text_bytes)?;
                let target = write_rules.existing(&x.path)?;
                let current = match read_disk(call, &abs)? {
                    Disk::Text(t) => t.text,
                    Disk::Binary { .. } => return Err(stale(vec![x.path.clone()])),
                };
                if current == head_text {
                    // Only line ends or the byte order mark differ: git writes HEAD's bytes.
                    if rb::filter_set(&git, &x.path).map_err(|e| git_error(call, &e))? {
                        return Err(ErrorBody::new(
                            ErrorCode::ProtectedPath,
                            "restoring this file would run a filter of the repository; roll it back in a terminal",
                        )
                        .with_data(json!({"rule": "git-filter"})));
                    }
                    rb::restore(&git, &head_sha, &x.path).map_err(|e| git_error(call, &e))?;
                } else {
                    write_text_over(call, project, &target, &before, &head_text).map_err(|e| {
                        if e.code == ErrorCode::Conflict {
                            stale(vec![x.path.clone()])
                        } else {
                            e
                        }
                    })?;
                    rb::unstage(&git, head.as_deref(), std::slice::from_ref(&x.path))
                        .map_err(|e| git_error(call, &e))?;
                }
                rolled_back.push(x.path.clone());
            }
            State::Changed(_) | State::Deleted(_) => {
                rb::restore(&git, &head_sha, &x.path).map_err(|e| git_error(call, &e))?;
                if !crate::policy::write::written_inside(&project.root, &abs, Kind::File) {
                    return Err(super::files_write::written_outside(call));
                }
                rolled_back.push(x.path.clone());
            }
            State::Added | State::Gone => {
                if rb::in_index(&git, &x.path).map_err(|e| git_error(call, &e))? {
                    rb::unstage(&git, head.as_deref(), std::slice::from_ref(&x.path))
                        .map_err(|e| git_error(call, &e))?;
                }
                if p.delete_added
                    && x.state == State::Added
                    && let Some(trash) = &trash
                {
                    let policy =
                        crate::policy::delete::DeletePolicy::from_config(&lock(&sup.config).delete)
                            .ok_or_else(internal)?;
                    policy.delete(Some(trash.as_ref()), abs.as_path())?;
                    trashed.push(x.path.clone());
                } else {
                    rolled_back.push(x.path.clone());
                }
            }
        }
    }
    call.journal_detail(
        json!({"files": rolled_back.len() + trashed.len(), "trashed": trashed.len()}),
    );
    to_value(&RolledBack {
        rolled_back,
        trashed,
        group: Some(ROLLBACK_GROUP.to_owned()),
        group_time_ms: Some(now),
    })
}

/// `git.undoCommit`.
pub fn undo_commit(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: UndoParams = params(raw)?;
    check_sha("headSha", &p.head_sha)?;
    let sup = &call.sup;
    sup.writes.take()?;
    let project = call.project()?;
    let _turn = sup.git_turn(&project.id)?;
    let (git, _) = sup.git_for(project)?;
    let undone = crate::git::undo::undo(&git, &p.head_sha)?;
    call.journal_detail(json!({"files": undone.paths.len()}));
    let branch = crate::upstream::current_branch(&project.root);
    mark_operation(call, project, &SystemMark::undo_commit(&p.head_sha, branch));
    to_value(&UndoneCommit {
        message: undone.message,
        paths: undone.paths,
    })
}

/// `git.messages`: the supervisor's own store; no git, no server.
pub fn messages(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let project = call.project()?;
    to_value(&CommitMessages {
        messages: call.sup.messages.list(&project.id),
    })
}
