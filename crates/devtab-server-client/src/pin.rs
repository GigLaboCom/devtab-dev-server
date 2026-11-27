//! The pin of the server (`pins/openidea-server.toml`, compiled in): its version, protocol and, per system and
//! architecture, the archive and the SHA-256 of the binary. A binary whose hash differs is never run; a system
//! without an entry runs no server.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

/// The pin file as committed.
pub const PIN_TOML: &str = include_str!("../../../pins/openidea-server.toml");

/// The key of this system's entry: `<os>-<arch>` as Rust names them (`macos-aarch64`).
pub fn target_key() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub version: String,
    pub protocol: u32,
    /// The entry of this system (empty fields when the pin has none: then every binary is refused).
    pub upstream: Upstream,
    /// Every entry, by `<os>-<arch>`.
    pub targets: BTreeMap<String, Upstream>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upstream {
    pub archive: String,
    pub archive_sha256: String,
    pub binary_sha256: String,
    pub licence: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinFile {
    version: String,
    protocol: u32,
    targets: BTreeMap<String, Upstream>,
}

impl Pin {
    /// Reads a pin file and picks the entry of the system `key`.
    pub fn parse(text: &str, key: &str) -> Result<Self, String> {
        let file: PinFile = toml::from_str(text).map_err(|e| e.to_string())?;
        let upstream = file.targets.get(key).cloned().unwrap_or(Upstream {
            archive: String::new(),
            archive_sha256: String::new(),
            binary_sha256: String::new(),
            licence: String::new(),
        });
        Ok(Self {
            version: file.version,
            protocol: file.protocol,
            upstream,
            targets: file.targets,
        })
    }
}

/// Why a binary is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinError {
    /// The binary cannot be read (missing, not a file, no permission).
    Unreadable(String),
    /// Its SHA-256 is not the pinned one.
    Mismatch { expected: String, actual: String },
    /// The pin has no server for this system and architecture.
    NoTarget(String),
}

impl std::fmt::Display for PinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PinError::Unreadable(e) => write!(f, "the server binary cannot be read: {e}"),
            PinError::NoTarget(key) => write!(f, "no server is pinned for this system ({key})"),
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
        Self::parse(PIN_TOML, &target_key()).expect("pins/openidea-server.toml parses")
    }

    /// Checks `binary` against the pinned SHA-256 of this system.
    pub fn verify(&self, binary: &Path) -> Result<(), PinError> {
        if self.upstream.binary_sha256.is_empty() {
            return Err(PinError::NoTarget(target_key()));
        }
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
    fn the_pin_is_a_table_of_systems() {
        let pin = Pin::pinned();
        assert_eq!(pin.targets.keys().collect::<Vec<_>>(), ["macos-aarch64"]);
        let other = Pin::parse(PIN_TOML, "linux-x86_64").unwrap();
        assert_eq!(other.version, "0.1.44");
        assert!(matches!(
            other.verify(Path::new("/bin/sh")),
            Err(PinError::NoTarget(_))
        ));
        assert!(Pin::parse("version = \"1\"\nprotocol = 2\n[upstream]\n", "x").is_err());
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
