//! Content-addressed copies (§7.3): `blobs/<sha256[..2]>/<sha256>.zst`, the SHA-256 of the file's bytes as they
//! were, compressed as a Zstandard frame. A copy is written to a temporary file (0600, created exclusively) and
//! renamed into place, so a reader never sees half of one; the same content is stored once.

use crate::dirs::ensure_private_dir;
use sha2::{Digest, Sha256};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// SHA-256 of bytes, lowercase hexadecimal.
pub fn sha256_hex(bytes: &[u8]) -> String {
    devtab_server_client::pin::hex(&Sha256::digest(bytes))
}

fn valid_sha(sha: &str) -> bool {
    sha.len() == 64
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Where the copy of `sha` lives under `blobs`.
pub fn path_of(blobs: &Path, sha: &str) -> PathBuf {
    blobs.join(&sha[..2]).join(format!("{sha}.zst"))
}

/// What storing did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub sha256: String,
    /// Bytes added to the store (0 when the content was there already).
    pub added_bytes: u64,
}

/// Stores `bytes` under `blobs` (created 0700 as needed).
pub fn put(blobs: &Path, bytes: &[u8]) -> io::Result<Stored> {
    static N: AtomicU64 = AtomicU64::new(0);
    let sha = sha256_hex(bytes);
    let target = path_of(blobs, &sha);
    let Some(dir) = target.parent() else {
        return Err(io::Error::other("no folder for the copy"));
    };
    ensure_private_dir(blobs)?;
    ensure_private_dir(dir)?;
    if std::fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_file()) {
        return Ok(Stored {
            sha256: sha,
            added_bytes: 0,
        });
    }
    let compressed =
        ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest);
    let tmp = dir.join(format!(
        "{sha}.tmp-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let written = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&compressed)?;
        f.sync_all()?;
        std::fs::rename(&tmp, &target)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(Stored {
        sha256: sha,
        added_bytes: compressed.len() as u64,
    })
}

/// The bytes of the copy `sha`, checked against their hash.
pub fn get(blobs: &Path, sha: &str) -> io::Result<Vec<u8>> {
    if !valid_sha(sha) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a SHA-256"));
    }
    let mut file = crate::sys::open_read_nofollow(&path_of(blobs, sha))?;
    let mut decoder =
        ruzstd::decoding::StreamingDecoder::new(&mut file).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    decoder.read_to_end(&mut bytes)?;
    if sha256_hex(&bytes) != sha {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the copy does not match its hash",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_copy_is_compressed_private_and_stored_once() {
        let dir = std::env::temp_dir().join(format!("devtabd-blob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let blobs = dir.join("blobs");
        let text = "line of a file\r\n".repeat(4000).into_bytes();
        let first = put(&blobs, &text).unwrap();
        assert!(first.added_bytes > 0 && first.added_bytes < text.len() as u64 / 10);
        let again = put(&blobs, &text).unwrap();
        assert_eq!(again.added_bytes, 0);
        assert_eq!(again.sha256, first.sha256);
        assert_eq!(get(&blobs, &first.sha256).unwrap(), text);
        let file = path_of(&blobs, &first.sha256);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        assert_eq!(mode(&blobs), 0o700);
        // A standard Zstandard frame.
        assert_eq!(
            &std::fs::read(&file).unwrap()[..4],
            &[0x28, 0xB5, 0x2F, 0xFD]
        );
        assert!(get(&blobs, "../x").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
