//! The pinned server (D51): built from `OpenIDEA`'s source at one commit — the `rev` of its crates in the workspace's
//! `Cargo.toml`, recorded in `Cargo.lock` — and run inside `devtabd`. Its version and protocol are what the handshake
//! expects; the tests of `devtab-server` check that these constants match the server that is built and the `rev`.
//!
//! Raising the pin goes with a companion release: a new `rev`, the server's own dependencies at the versions of its
//! `Cargo.lock` at that commit, golden answers taken again (`script/golden`), the contract tests, and a read of what
//! the new server allows in restricted mode (`docs/development.md`).

/// Where the server's source comes from.
pub const UPSTREAM_REPOSITORY: &str = "https://github.com/l0ng-ai/openidea";
/// The commit it is built from.
pub const UPSTREAM_COMMIT: &str = "bf36cc08019a1be78c151245c67dcd872a9c37b5";
/// The server's version at that commit, as its `initialize` reports it.
pub const SERVER_VERSION: &str = "0.1.44";
/// The protocol it speaks.
pub const SERVER_PROTOCOL: u32 = 2;
/// The server's licence.
pub const SERVER_LICENCE: &str = "Apache-2.0";

/// What the handshake expects of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub version: String,
    pub protocol: u32,
}

impl Pin {
    /// The pinned server.
    pub fn pinned() -> Self {
        Self {
            version: SERVER_VERSION.to_owned(),
            protocol: SERVER_PROTOCOL,
        }
    }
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
    fn the_pin_names_one_commit() {
        assert_eq!(UPSTREAM_COMMIT.len(), 40);
        assert!(UPSTREAM_COMMIT.bytes().all(|b| b.is_ascii_hexdigit()));
        let pin = Pin::pinned();
        assert_eq!(pin.version, "0.1.44");
        assert_eq!(pin.protocol, 2);
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
    }
}
