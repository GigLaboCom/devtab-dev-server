//! The pin of the server (`pins/openidea-server.toml`, compiled in): its version, protocol and SHA-256. A binary
//! whose hash differs is never run.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// The pin file as committed.
pub const PIN_TOML: &str = include_str!("../../../pins/openidea-server.toml");

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pin {
    pub version: String,
    pub protocol: u32,
    pub upstream: Upstream,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Upstream {
    pub archive: String,
    pub archive_sha256: String,
    pub binary_sha256: String,
    pub licence: String,
}

/// Why a binary is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinError {
    /// The binary cannot be read (missing, not a file, no permission).
    Unreadable(String),
    /// Its SHA-256 is not the pinned one.
    Mismatch { expected: String, actual: String },
}

impl std::fmt::Display for PinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PinError::Unreadable(e) => write!(f, "the server binary cannot be read: {e}"),
            PinError::Mismatch { expected, actual } => {
                write!(
                    f,
                    "the server binary's SHA-256 is {actual}, the pin says {expected}"
                )
            }
        }
    }
}

impl std::error::Error for PinError {}

impl Pin {
    /// The compiled-in pin.
    ///
    /// # Panics
    /// When the committed pin file does not parse (a build error, caught by this crate's tests).
    pub fn pinned() -> Self {
        #[allow(clippy::expect_used)]
        toml::from_str(PIN_TOML).expect("pins/openidea-server.toml parses")
    }

    /// Checks `binary` against the pinned SHA-256.
    pub fn verify(&self, binary: &Path) -> Result<(), PinError> {
        let actual = sha256_file(binary).map_err(|e| PinError::Unreadable(e.to_string()))?;
        if actual.eq_ignore_ascii_case(&self.upstream.binary_sha256) {
            Ok(())
        } else {
            Err(PinError::Mismatch {
                expected: self.upstream.binary_sha256.clone(),
                actual,
            })
        }
    }
}

/// The SHA-256 of a file, hex; refuses anything but a regular file.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Lowercase hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_committed_pin_parses() {
        let pin = Pin::pinned();
        assert_eq!(pin.version, "0.1.44");
        assert_eq!(pin.protocol, 2);
        assert_eq!(pin.upstream.binary_sha256.len(), 64);
        assert_eq!(pin.upstream.licence, "Apache-2.0");
    }

    #[test]
    fn a_binary_with_another_hash_is_refused() {
        let dir = std::env::temp_dir().join(format!("devtab-pin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("openidea-server");
        std::fs::write(&fake, b"not the server").unwrap();
        let err = Pin::pinned().verify(&fake).unwrap_err();
        assert!(matches!(err, PinError::Mismatch { .. }), "{err}");
        assert!(matches!(
            Pin::pinned().verify(&dir.join("missing")),
            Err(PinError::Unreadable(_))
        ));
        assert!(matches!(
            Pin::pinned().verify(&dir),
            Err(PinError::Unreadable(_))
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
