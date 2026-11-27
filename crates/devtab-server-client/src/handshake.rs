//! The handshake (§2.6, step 5): `initialize` reports the pinned version and protocol; `commands` lists every
//! command of the enum; the server's trust list is empty. Anything else and the server is not used.

use crate::commands::{Command, Window};
use crate::pin::Pin;
use crate::rpc::{Client, Protocol, ServerError};
use crate::types::{ServerInfo, TrustList};
use serde_json::json;
use std::time::Duration;

/// Why the server is refused after it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeError {
    Server(ServerError),
    /// `initialize` reported another version or protocol.
    Version {
        version: String,
        protocol: u32,
    },
    /// Commands of the enum the server does not offer.
    MissingCommands(Vec<String>),
    /// The server trusts something: the companion never lets it.
    TrustNotEmpty,
    Shape(String),
}

impl std::fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HandshakeError::Server(e) => e.fmt(f),
            HandshakeError::Version { version, protocol } => {
                write!(
                    f,
                    "the server reports version {version}, protocol {protocol}; the pin says otherwise"
                )
            }
            HandshakeError::MissingCommands(c) => {
                write!(f, "the server lacks commands: {}", c.join(", "))
            }
            HandshakeError::TrustNotEmpty => f.write_str("the server's trust list is not empty"),
            HandshakeError::Shape(m) => write!(f, "unexpected answer in the handshake: {m}"),
        }
    }
}

impl std::error::Error for HandshakeError {}

impl From<ServerError> for HandshakeError {
    fn from(e: ServerError) -> Self {
        HandshakeError::Server(e)
    }
}

const TIMEOUT: Duration = Duration::from_secs(15);

/// Runs the handshake; returns the server's version.
pub fn handshake(client: &Client, pin: &Pin) -> Result<String, HandshakeError> {
    let info: ServerInfo = serde_json::from_value(client.request(
        Protocol::Initialize,
        &json!({"version": pin.protocol}),
        TIMEOUT,
    )?)
    .map_err(|e| HandshakeError::Shape(e.to_string()))?;
    if info.version != pin.version || info.protocol != pin.protocol {
        return Err(HandshakeError::Version {
            version: info.version,
            protocol: info.protocol,
        });
    }
    let offered: Vec<String> =
        serde_json::from_value(client.request(Protocol::Commands, &json!({}), TIMEOUT)?)
            .map_err(|e| HandshakeError::Shape(e.to_string()))?;
    let missing: Vec<String> = Command::ALL
        .iter()
        .filter(|c| !offered.iter().any(|o| o == *c))
        .map(|c| (*c).to_owned())
        .collect();
    if !missing.is_empty() {
        return Err(HandshakeError::MissingCommands(missing));
    }
    check_trust_empty(client)?;
    Ok(info.version)
}

/// Asks the server for its trust decisions; any location or project is a refusal.
pub fn check_trust_empty(client: &Client) -> Result<(), HandshakeError> {
    let trust: TrustList = serde_json::from_value(client.invoke(
        &Window::control(),
        &Command::ProjectTrustList,
        TIMEOUT,
    )?)
    .map_err(|e| HandshakeError::Shape(e.to_string()))?;
    if trust.locations.is_empty() && trust.projects.is_empty() {
        Ok(())
    } else {
        Err(HandshakeError::TrustNotEmpty)
    }
}
