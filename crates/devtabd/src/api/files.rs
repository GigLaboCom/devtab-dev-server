//! `file.read` and `files.find` (§4.6, §5.3, §5.5). Secrets are read like any file and flagged (decided:
//! read-only); binary files and texts above the limit are refused before the text is loaded.

use super::tree::IgnoredLookup;
use super::{Call, invalid_field, params, text_hash, to_value};
use crate::policy::paths::{self, not_found};
use crate::sys::MetadataExt as _;
use devtab_companion_api::errors::{ErrorBody, ErrorCode};
use devtab_companion_api::methods::{FileText, FindParams, FoundFile, LineEnding, PathParams};
use devtab_server_client::types::{DocumentInfo, FileMatch, Probe};
use devtab_server_client::{AbsPath, Command};
use serde_json::{Value, json};
use std::io::Read as _;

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

/// The line ends of a file, counted in its bytes (not taken from the server, whose answer is the majority, and
/// with `EditorConfig` would be a setting rather than the file). UTF-16 is counted in code units; every other encoding
/// the server reads keeps CR and LF as single bytes that occur in no other character.
pub fn line_ending_of(bytes: &[u8], encoding: &str) -> LineEnding {
    let encoding = encoding.to_ascii_lowercase();
    let units: Box<dyn Iterator<Item = u16>> = match encoding.as_str() {
        "utf-16le" => Box::new(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]])),
        ),
        "utf-16be" => Box::new(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes([c[0], c[1]])),
        ),
        _ => Box::new(bytes.iter().map(|&b| u16::from(b))),
    };
    let (mut lf, mut crlf, mut cr) = (0u64, 0u64, 0u64);
    let mut after_cr = false;
    for unit in units {
        match unit {
            0x0D => {
                cr += u64::from(after_cr);
                after_cr = true;
            }
            0x0A if after_cr => {
                crlf += 1;
                after_cr = false;
            }
            0x0A => lf += 1,
            _ => {
                cr += u64::from(after_cr);
                after_cr = false;
            }
        }
    }
    cr += u64::from(after_cr);
    match (lf, crlf, cr) {
        (_, 0, 0) => LineEnding::Lf,
        (0, _, 0) => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    }
}

/// The bytes of a regular file, read without following a symlink, at most `limit` + 1 of them.
pub fn read_bytes(path: &std::path::Path, limit: u64) -> Result<Vec<u8>, ErrorBody> {
    let file = crate::sys::open_read_nofollow(path).map_err(|_| not_found())?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| not_found())?;
    Ok(bytes)
}

/// Opens a document in the server, in the encoding the file was first read in when the server now guesses another
/// for it (`crate::encodings`): the caller closes it.
pub fn open_doc(call: &Call, abs: &AbsPath) -> Result<DocumentInfo, ErrorBody> {
    let doc: DocumentInfo = call.invoke_as(&Command::DocOpen { path: abs.clone() })?;
    let key = abs.as_path().to_string_lossy();
    let Some(encoding) = call.sup.encodings.decide(&key, &doc.encoding, doc.has_bom) else {
        return Ok(doc);
    };
    let reloaded = call.invoke(&Command::DocReloadAs {
        doc: doc.id,
        encoding: encoding.clone(),
    });
    if reloaded.is_err() {
        // The server refused the encoding (the file holds bytes it cannot decode as it): the guess stands.
        call.sup.encodings.forget(&key);
        let _ = call.sup.encodings.decide(&key, &doc.encoding, doc.has_bom);
        return Ok(doc);
    }
    // The document as it is now: opening it again gives its state and takes a second reference, closed here.
    let again: DocumentInfo = call.invoke_as(&Command::DocOpen { path: abs.clone() })?;
    let _ = call.invoke(&Command::DocClose { doc: doc.id });
    Ok(again)
}

/// Opens a regular file as a document of the server, as `file.read` reads it (`fs_probe`, then `doc_open`; in
/// restricted mode opening a document starts nothing), runs `with` on it and closes it: binary files and texts above
/// the limit are refused before the text is loaded. `with` gets the document and the file's bytes; a binary file
/// gives `Err` with its size, and is not opened.
pub fn with_disk_doc<T>(
    call: &Call,
    abs: &AbsPath,
    with: impl FnOnce(DocumentInfo, &[u8]) -> Result<T, ErrorBody>,
) -> Result<Result<T, u64>, ErrorBody> {
    let limits = &call.sup.limits;
    let meta = std::fs::metadata(abs.as_path()).map_err(|_| not_found())?;
    if !meta.is_file() {
        return Err(not_found());
    }
    let size = meta.size();
    if size > limits.max_text_bytes {
        return Err(too_large(size, limits.max_text_bytes));
    }
    let bytes = read_bytes(abs.as_path(), limits.max_text_bytes)?;
    let sniffed = usize::try_from(limits.binary_sniff_bytes).unwrap_or(usize::MAX);
    if bytes.iter().take(sniffed).any(|&b| b == 0) {
        return Ok(Err(size));
    }
    let probe: Probe = call.invoke_as(&Command::FsProbe { path: abs.clone() })?;
    if probe.binary {
        return Ok(Err(probe.size));
    }
    let doc = open_doc(call, abs)?;
    let id = doc.id;
    let done = if doc.text.len() as u64 > limits.max_text_bytes {
        Err(too_large(doc.text.len() as u64, limits.max_text_bytes))
    } else {
        with(doc, &bytes)
    };
    let _ = call.invoke(&Command::DocClose { doc: id });
    done.map(Ok)
}

/// Reads a regular file through the server's document layer ([`with_disk_doc`]).
pub fn read_disk(call: &Call, abs: &AbsPath) -> Result<Disk, ErrorBody> {
    let read = with_disk_doc(call, abs, |doc, bytes| {
        Ok(DiskText {
            line_ending: line_ending_of(bytes, &doc.encoding),
            text: doc.text,
            encoding: doc.encoding,
            bom: doc.has_bom,
            large: doc.large,
        })
    })?;
    Ok(match read {
        Ok(text) => Disk::Text(text),
        Err(size) => Disk::Binary { size },
    })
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
    let secrets = call.sup.secret_names();
    let secret =
        secrets.is_secret(canonical_leaf) || rel.leaf().is_some_and(|l| secrets.is_secret(l));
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
        // The write policy's own classification (rule 6), `core.hooksPath` included.
        protected: super::files_write::rules(call, project)
            .marked(&resolved.canonical_rel)
            .is_some(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends_are_counted_in_the_file_s_bytes() {
        assert_eq!(line_ending_of(b"a\nb\n", "utf-8"), LineEnding::Lf);
        assert_eq!(line_ending_of(b"no line end", "utf-8"), LineEnding::Lf);
        assert_eq!(
            line_ending_of(b"a\r\nb\r\n", "windows-1252"),
            LineEnding::Crlf
        );
        assert_eq!(line_ending_of(b"a\r\nb\n", "utf-8"), LineEnding::Mixed);
        assert_eq!(line_ending_of(b"a\rb\r", "utf-8"), LineEnding::Mixed);
        let utf16: Vec<u8> = "a\r\nb\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(line_ending_of(&utf16, "UTF-16LE"), LineEnding::Crlf);
        let utf16: Vec<u8> = "\u{d0a}\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(line_ending_of(&utf16, "utf-16be"), LineEnding::Lf);
    }
}
