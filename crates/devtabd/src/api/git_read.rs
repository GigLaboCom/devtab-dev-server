//! `git.status`, `git.identity`, `diff.sides`, `git.hunks` — through the server's restricted git (its guard `-c`
//! options keep fsmonitor, hooks, external diff and text conversion off): in any class, a read runs nothing a
//! repository's configuration names (F13). The exceptions are `git.status.headUndoable` and `git.status.head` in a
//! writable project: the check of `git.undoCommit` (`git::undo::check`) and the last commit's `log`, with the
//! companion's own git, guarded, which runs nothing a repository's configuration names either; a view project runs
//! no git of the companion's.

use super::files::{Disk, read_disk, too_large};
use super::history::{Point, point_text};
use super::{Call, invalid_field, params, text_hash, to_value};
use crate::policy::paths::{self, RelPath};
use devtab_companion_api::errors::ErrorBody;
use devtab_companion_api::methods::{
    Change, DiffBase, DiffFlags, DiffParams, DiffSides, GitHunks, GitIdentity, GitStatus,
    HeadCommit, HeadUndoReason, Hunk, IndexedHunk, LineEnding, NamedBase, PathParams,
    ProjectParams, Side, Signing, StatusFile, StatusGroup,
};
use devtab_server_client::commands::{ConfigKey, Rev};
use devtab_server_client::types::{BranchInfo, LineHunk, StatusEntry};
use devtab_server_client::{AbsPath, Command};
use serde_json::Value;
use std::path::Path;

fn change(kind: &str) -> Change {
    match kind {
        "added" => Change::Added,
        "deleted" => Change::Deleted,
        "renamed" => Change::Renamed,
        "untracked" => Change::Untracked,
        "conflicted" => Change::Conflicted,
        _ => Change::Modified,
    }
}

/// The version of a changed file on disk: the same hash `file.read` gives (SHA-256 of the text as the server's
/// document layer decodes it), so that one value means one thing across the API. Only for a regular file inside
/// the root (by `lstat`), within the text limit; binary files have none.
pub fn disk_text_hash(call: &Call, root: &Path, rel: &str) -> Option<String> {
    let rel = paths::parse(rel, &call.sup.limits).ok()?;
    let resolved = paths::regular_file_for_history(root, &rel).ok()?;
    let meta = std::fs::symlink_metadata(resolved.abs.as_path()).ok()?;
    if meta.len() > call.sup.limits.max_text_bytes {
        return None;
    }
    match read_disk(call, &resolved.abs).ok()? {
        Disk::Text(t) => Some(text_hash(&t.text)),
        Disk::Binary { .. } => None,
    }
}

/// SHA-256 (hex) of the bytes of a regular file inside the root (by `lstat`, read without following a symlink);
/// `None` for anything else.
pub fn disk_bytes_hash(
    root: &Path,
    rel: &str,
    limits: &devtab_companion_api::limits::Limits,
) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read as _;
    let rel = paths::parse(rel, limits).ok()?;
    let resolved = paths::regular_file_for_history(root, &rel).ok()?;
    let mut file = crate::sys::open_read_nofollow(resolved.abs.as_path()).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return None,
        }
    }
    Some(devtab_server_client::pin::hex(&hasher.finalize()))
}

pub fn status_entries(call: &Call) -> Result<Vec<StatusEntry>, ErrorBody> {
    call.invoke_as(&Command::VcsStatus)
}

pub fn status(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let project = call.project()?;
    let entries = status_entries(call)?;
    let branch: BranchInfo = call.invoke_as(&Command::VcsBranchInfo {
        repo: project.abs_root.clone(),
    })?;
    // The policy of `tree.list.secret`, by the file's name (D53).
    let secrets = call.sup.secret_names();
    let files = entries
        .into_iter()
        .filter_map(|e| {
            let path = paths::server_path_to_rel(&project.root, &e.path)?;
            let kind = e
                .unstaged
                .clone()
                .or_else(|| e.staged.clone())
                .unwrap_or_default();
            let change = change(&kind);
            let untracked = change == Change::Untracked;
            let disk_hash = disk_text_hash(call, &project.root, &path);
            let disk_bytes_hash = if disk_hash.is_none() {
                disk_bytes_hash(&project.root, &path, &call.sup.limits)
            } else {
                None
            };
            let secret = secrets.is_secret(path.rsplit('/').next().unwrap_or(&path));
            Some(StatusFile {
                disk_hash,
                disk_bytes_hash,
                path,
                group: if untracked {
                    StatusGroup::Unversioned
                } else {
                    StatusGroup::Changes
                },
                change,
                renamed_from: e
                    .renamed_from
                    .as_deref()
                    .and_then(|r| paths::server_path_to_rel(&project.root, r)),
                staged_outside: e.staged.is_some() && !untracked,
                secret,
            })
        })
        .collect();
    let head_undo_reason = head_undo_reason(call);
    to_value(&GitStatus {
        head_sha: branch.head_commit,
        branch: branch.head,
        files,
        head_undoable: head_undo_reason.is_none(),
        head_undo_reason,
        head: head_commit(call),
    })
}

/// `git.status.head`: the last commit, with the companion's own git (guarded) in a writable project only; a view
/// project runs no git of the companion's (its row's scope is the one of `git.undoCommit`, whose window shows it).
pub fn head_commit(call: &Call) -> Option<HeadCommit> {
    let project = call.project().ok()?;
    let undo = crate::policy::allowlist::rule("git.undoCommit")?;
    if !crate::policy::classes::method_allowed(undo.scope, project.class) {
        return None;
    }
    let (git, _) = call.sup.git_for(project).ok()?;
    crate::git::outgoing::head_commit(&git).ok().flatten()
}

/// Why `git.undoCommit` of HEAD would not pass its checks now, `None` when it would: its allowlist row's scope
/// against the project's class, then the rule of `git::undo::check`.
pub fn head_undo_reason(call: &Call) -> Option<HeadUndoReason> {
    let Ok(project) = call.project() else {
        return Some(HeadUndoReason::Unknown);
    };
    let Some(undo) = crate::policy::allowlist::rule("git.undoCommit") else {
        return Some(HeadUndoReason::Unknown);
    };
    crate::git::undo::head_undoable(undo.scope, project.class, || {
        call.sup.git_for(project).ok().map(|(git, _)| git)
    })
}

pub fn identity(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let _p: ProjectParams = params(raw)?;
    let repo = call.project()?.abs_root.clone();
    let get = |key| -> Result<Option<String>, ErrorBody> {
        call.invoke_as::<Option<String>>(&Command::VcsConfigGet {
            repo: repo.clone(),
            key,
        })
    };
    let sign = get(ConfigKey::CommitGpgSign)?;
    to_value(&GitIdentity {
        name: get(ConfigKey::UserName)?,
        email: get(ConfigKey::UserEmail)?,
        signing: Signing {
            enabled: sign.is_some_and(|v| {
                matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1")
            }),
            format: get(ConfigKey::GpgFormat)?,
        },
    })
}

/// A file at a revision: `None` when the file does not exist there.
fn file_at(call: &Call, abs: &AbsPath, rev: Rev) -> Result<Option<String>, ErrorBody> {
    match call.invoke(&Command::VcsFileAt {
        path: abs.clone(),
        rev,
    }) {
        Ok(Value::String(text)) => Ok(Some(text)),
        Ok(_) => Ok(None),
        Err(e) if e.code == devtab_companion_api::errors::ErrorCode::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn map_hunks(hunks: Vec<LineHunk>) -> Vec<Hunk> {
    hunks
        .into_iter()
        .map(|h| Hunk {
            old_start: h.old_start,
            old_lines: h.old_lines,
            start: h.start,
            lines: h.lines,
        })
        .collect()
}

pub(super) fn line_count(text: &str) -> u32 {
    u32::try_from(text.lines().count()).unwrap_or(u32::MAX)
}

fn status_of(call: &Call, root: &Path, rel: &str) -> Result<Option<StatusEntry>, ErrorBody> {
    Ok(status_entries(call)?
        .into_iter()
        .find(|e| paths::server_path_to_rel(root, &e.path).as_deref() == Some(rel)))
}

// One straight sequence: check the base, read the disk side, read the base, flags, hunks.
#[allow(clippy::too_many_lines)]
pub fn sides(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: DiffParams = params(raw)?;
    let project = call.project()?;
    let limit = call.sup.limits.max_text_bytes;
    let rel = paths::parse(&p.path, &call.sup.limits)?;
    if rel.is_root() {
        return Err(paths::not_found());
    }
    // The base is checked before anything is read.
    let point = match &p.base {
        DiffBase::Rev { rev } if Rev::commit(rev).is_none() => {
            return Err(invalid_field(
                "base",
                "rev must be 7 to 64 hexadecimal characters",
            ));
        }
        DiffBase::Point { point } => {
            Some(Point::decode(point).ok_or_else(|| invalid_field("base", "not a history point"))?)
        }
        _ => None,
    };
    let (resolved, exists) = paths::resolve_maybe_missing(&project.root, &rel)?;
    let mut flags = DiffFlags {
        crlf: false,
        binary: false,
        renamed_from: None,
        conflicted: false,
        utf8: true,
    };
    let new = if exists {
        match read_disk(call, &resolved.abs)? {
            Disk::Binary { .. } => {
                flags.binary = true;
                Side {
                    text: None,
                    exists: true,
                }
            }
            Disk::Text(t) => {
                flags.crlf = t.line_ending != LineEnding::Lf;
                flags.utf8 = t.encoding.eq_ignore_ascii_case("utf-8");
                Side {
                    text: Some(t.text),
                    exists: true,
                }
            }
        }
    } else {
        Side {
            text: None,
            exists: false,
        }
    };
    let old_text = match &p.base {
        DiffBase::Named(NamedBase::Head) => file_at(call, &resolved.abs, Rev::Head)?,
        DiffBase::Named(NamedBase::Index) => file_at(call, &resolved.abs, Rev::Index)?,
        DiffBase::Rev { rev } => {
            let rev = Rev::commit(rev).ok_or_else(|| {
                invalid_field("base", "rev must be 7 to 64 hexadecimal characters")
            })?;
            file_at(call, &resolved.abs, rev)?
        }
        DiffBase::Point { .. } => {
            let point = point.ok_or_else(super::internal)?;
            // The file's own point, or one of an earlier path of it, from before a rename the page made.
            let links = call.sup.history.renames(&call.sup, &project.id);
            if !crate::snapshots::renames::belongs(
                &links,
                &resolved.canonical_rel,
                &point.rel,
                point.time_ms,
            ) {
                return Err(invalid_field("base", "the point belongs to another file"));
            }
            Some(point_text(call, &point)?)
        }
    };
    if let Some(t) = &old_text
        && t.len() as u64 > limit
    {
        return Err(too_large(t.len() as u64, limit));
    }
    if let Some(entry) = status_of(call, &project.root, &resolved.canonical_rel)? {
        flags.conflicted = entry.unstaged.as_deref() == Some("conflicted")
            || entry.staged.as_deref() == Some("conflicted");
        flags.renamed_from = entry
            .renamed_from
            .as_deref()
            .and_then(|r| paths::server_path_to_rel(&project.root, r));
    }
    let hunks = match (&old_text, &new.text) {
        (Some(o), Some(n)) => map_hunks(call.invoke_as(&Command::VcsDiffHunks {
            old_text: o.clone(),
            new_text: n.clone(),
        })?),
        (None, Some(n)) if !n.is_empty() => vec![Hunk {
            old_start: 0,
            old_lines: 0,
            start: 0,
            lines: line_count(n),
        }],
        (Some(o), None) if !flags.binary && !o.is_empty() => {
            vec![Hunk {
                old_start: 0,
                old_lines: line_count(o),
                start: 0,
                lines: 0,
            }]
        }
        _ => Vec::new(),
    };
    to_value(&DiffSides {
        old: Side {
            exists: old_text.is_some(),
            text: old_text,
        },
        new,
        hunks,
        flags,
    })
}

pub fn hunks(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PathParams = params(raw)?;
    let project = call.project()?;
    let rel: RelPath = paths::parse(&p.path, &call.sup.limits)?;
    if rel.is_root() {
        return Err(paths::not_found());
    }
    let (resolved, exists) = paths::resolve_maybe_missing(&project.root, &rel)?;
    // A folder — a submodule, or a repository inside the project that `git.status` lists as one untracked entry — has
    // no text at HEAD or on disk: it is answered before anything is read, since the server, asked for its text at
    // HEAD, fails (`invalidInput`) and the page would get `internal` on every refresh.
    if exists && std::fs::symlink_metadata(resolved.abs.as_path()).is_ok_and(|m| m.is_dir()) {
        return to_value(&GitHunks {
            hunks: Vec::new(),
            head_hash: None,
            disk_hash: None,
            chunkable: false,
            reason: Some("submodule".to_owned()),
        });
    }
    let head = file_at(call, &resolved.abs, Rev::Head)?;
    let head_hash = head.as_deref().map(text_hash);
    let not_chunkable = |reason: &str, disk_hash: Option<String>| {
        to_value(&GitHunks {
            hunks: Vec::new(),
            head_hash: head_hash.clone(),
            disk_hash,
            chunkable: false,
            reason: Some(reason.to_owned()),
        })
    };
    if !exists {
        return not_chunkable("deleted", None);
    }
    let disk = match read_disk(call, &resolved.abs)? {
        Disk::Binary { .. } => return not_chunkable("binary", None),
        Disk::Text(t) => t,
    };
    let disk_hash = Some(text_hash(&disk.text));
    if !disk.encoding.eq_ignore_ascii_case("utf-8") {
        return not_chunkable("not-utf8", disk_hash);
    }
    // A lone carriage return makes the lines of the raw bytes differ from the lines of the text the hunks count.
    let raw = super::files::read_bytes(resolved.abs.as_path(), call.sup.limits.max_text_bytes)?;
    if raw
        .iter()
        .enumerate()
        .any(|(i, b)| *b == b'\r' && raw.get(i + 1) != Some(&b'\n'))
    {
        return not_chunkable("line-ends", disk_hash);
    }
    if let Some(entry) = status_of(call, &project.root, &resolved.canonical_rel)? {
        if entry.unstaged.as_deref() == Some("conflicted")
            || entry.staged.as_deref() == Some("conflicted")
        {
            return not_chunkable("conflicted", disk_hash);
        }
        if entry.renamed_from.is_some() {
            return not_chunkable("renamed", disk_hash);
        }
    }
    // Not in HEAD (untracked, or added to the index only): `git.commit` takes such a file whole and refuses a choice
    // of its hunks (`hunks-unsupported`, `new-file`).
    if head.is_none() {
        return not_chunkable("new-file", disk_hash);
    }
    let raw_hunks: Vec<LineHunk> = call.invoke_as(&Command::VcsLineHunks {
        path: resolved.abs.clone(),
    })?;
    let hunks = raw_hunks
        .into_iter()
        .enumerate()
        .map(|(i, h)| IndexedHunk {
            index: u32::try_from(i).unwrap_or(u32::MAX),
            old_start: h.old_start,
            old_lines: h.old_lines,
            start: h.start,
            lines: h.lines,
        })
        .collect();
    to_value(&GitHunks {
        hunks,
        head_hash,
        disk_hash,
        chunkable: true,
        reason: None,
    })
}
