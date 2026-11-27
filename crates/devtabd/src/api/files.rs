//! `file.read` and `files.find` (§4.6, §5.3, §5.5). Secrets are read like any file and flagged (decided:
//! read-only); binary files and texts above the limit are refused before the text is loaded.

use super::tree::IgnoredLookup;
use super::{Call, invalid_field, params, text_hash, to_value};
use crate::policy::paths::{self, not_found};
use crate::policy::secrets::{is_protected, is_secret};
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{FileText, FindParams, FoundFile, LineEnding, PathParams};
use devtab_server_client::types::{DocumentInfo, FileMatch, Probe};
use devtab_server_client::{AbsPath, Command};
use serde_json::{Value, json};
use std::io::Read as _;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

/// A file's text as the server decoded it.
pub struct DiskText {
    pub text: String,
    pub encoding: String,
    pub bom: bool,
    pub line_ending: LineEnding,
    pub large: bool,
}

/// What a regular file on disk holds.
pub enum Disk {
    Text(DiskText),
    Binary { size: u64 },
}

pub fn too_large(size: u64, limit: u64) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::TooLarge,
        "the file is larger than the companion shows",
    )
    .with_data(json!({"size": size, "limit": limit}))
}

pub fn binary(size: u64) -> ErrorBody {
    ErrorBody::new(ErrorCode::Binary, "the file is binary").with_data(json!({"size": size}))
}

fn line_ending(server: &str) -> LineEnding {
    match server.to_ascii_lowercase().as_str() {
        "lf" => LineEnding::Lf,
        "crlf" => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    }
}

/// Whether the first bytes of a file contain a NUL (read without following a symlink).
fn sniff_binary(path: &std::path::Path, limit: u64) -> Result<bool, ErrorBody> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| not_found())?;
    let mut head = Vec::new();
    file.take(limit)
        .read_to_end(&mut head)
        .map_err(|_| not_found())?;
    Ok(head.contains(&0))
}

/// Reads a regular file through the server's document layer (`fs_probe`, then `doc_open` / `doc_close`; in
/// restricted mode opening a document starts nothing).
pub fn read_disk(call: &Call, abs: &AbsPath) -> Result<Disk, ErrorBody> {
    let limits = &call.sup.limits;
    let meta = std::fs::metadata(abs.as_path()).map_err(|_| not_found())?;
    if !meta.is_file() {
        return Err(not_found());
    }
    let size = meta.size();
    if size > limits.max_text_bytes {
        return Err(too_large(size, limits.max_text_bytes));
    }
    if sniff_binary(abs.as_path(), limits.binary_sniff_bytes)? {
        return Ok(Disk::Binary { size });
    }
    let probe: Probe = call.invoke_as(&Command::FsProbe { path: abs.clone() })?;
    if probe.binary {
        return Ok(Disk::Binary { size: probe.size });
    }
    let doc: DocumentInfo = call.invoke_as(&Command::DocOpen { path: abs.clone() })?;
    let _ = call.invoke(&Command::DocClose { doc: doc.id });
    if doc.text.len() as u64 > limits.max_text_bytes {
        return Err(too_large(doc.text.len() as u64, limits.max_text_bytes));
    }
    Ok(Disk::Text(DiskText {
        line_ending: line_ending(&doc.line_ending),
        text: doc.text,
        encoding: doc.encoding,
        bom: doc.has_bom,
        large: doc.large,
    }))
}

pub fn read(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: PathParams = params(raw)?;
    let project = call.project()?;
    let rel = paths::parse(&p.path, &call.sup.limits)?;
    if rel.is_root() {
        return Err(not_found());
    }
    let resolved = paths::resolve(&project.root, &rel)?;
    let meta = std::fs::metadata(resolved.abs.as_path()).map_err(|_| not_found())?;
    let size = meta.size();
    #[allow(clippy::cast_precision_loss)]
    let mtime_ms = meta.mtime() as f64 * 1000.0
        + f64::from(u32::try_from(meta.mtime_nsec() / 1_000_000).unwrap_or(0));
    let text = match read_disk(call, &resolved.abs)? {
        Disk::Binary { size } => return Err(binary(size)),
        Disk::Text(t) => t,
    };
    let canonical_leaf = resolved
        .canonical_rel
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let secret = is_secret(canonical_leaf) || rel.leaf().is_some_and(is_secret);
    to_value(&FileText {
        hash: text_hash(&text.text),
        text: text.text,
        size,
        mtime_ms,
        encoding: text.encoding,
        bom: text.bom,
        line_ending: text.line_ending,
        large: text.large,
        secret,
        protected: is_protected(&resolved.canonical_rel),
    })
}

pub fn find(call: &Call, raw: Value) -> Result<Value, ErrorBody> {
    let p: FindParams = params(raw)?;
    if p.query.is_empty() || p.query.len() > 1024 || p.query.chars().any(paths::is_control) {
        return Err(invalid_field(
            "query",
            "the query must be 1 to 1024 characters without control characters",
        ));
    }
    let max = u32::try_from(call.sup.limits.max_find_results).unwrap_or(100);
    let limit = p.limit.unwrap_or(max);
    if limit == 0 || limit > max {
        return Err(invalid_field("limit", "limit must be between 1 and 100"));
    }
    let project = call.project()?;
    let matches: Vec<FileMatch> = call.invoke_as(&Command::FindFiles {
        query: p.query,
        limit,
    })?;
    let mut ignored = IgnoredLookup::new(call)?;
    let found: Vec<FoundFile> = matches
        .into_iter()
        .filter_map(|m| {
            let rel = paths::server_path_to_rel(&project.root, &m.path)?;
            Some(FoundFile {
                ignored: ignored.ignored(&rel),
                path: rel,
                score: m.score,
                indices: m.indices,
            })
        })
        .collect();
    to_value(&found)
}
